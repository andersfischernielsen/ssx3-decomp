//! `src/sound/asyncsys.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;














use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    
    
    
    
    
    
    (0x0028_aaf8, snd_load_queue_update, "SndLoadQueue_Update"),
    
    
    (0x0028_b320, snd_bank_load, "SndBank_Load"),
    
    
    
    
    
    
];

/// The audio app / view objects: `world + 0x84` is the audio system, its
/// `+0x84` the app, and the app's `+0x10` the view count.
pub(crate) mod audio {


}

// ---------------------------------------------------------------------------
// Callees (same-shard direct calls; cross-shard ones stay `call_ptr`s).

pub(crate) mod callee {





}



// ---------------------------------------------------------------------------
// Sound bank (a doubly-linked list of banks).



// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `lw` at `addr` (sign-extended into the 64-bit register).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, addr: u32) -> u64 {
    c.lw(addr)
}


// ---------------------------------------------------------------------------
// SSXAudioSystem singletons.


// D_004A1208


// ---------------------------------------------------------------------------
// Audio system.





// ---------------------------------------------------------------------------
// Sound.

// ---------------------------------------------------------------------------
// Leaves: constants and field setters.


/// `void SndLoadQueue::Update()` (0x28aaf8, `src/sound/asyncsys.cpp`): polls
/// the sound load queue's current asynchronous file read.
///
/// Nothing to do unless a load is running (`self+0x4`). The kind of the
/// current request (ring at `+0x1ac`; rings are `{size, data, head, tail}`,
/// the others at `+0x18c` ids, `+0x19c` name slots of 64 bytes at `+0xc`,
/// `+0x1bc` parameters) picks what happens when `AsyncFile_IsDone(handle)`
/// reports completion: kinds 0 and 2 load a sound bank
/// (`AsyncFile_GetResult`, `SND_BankAdd`; a bank that is not resident is
/// removed, copied to memory the owner allocates through vtable `+0x18`
/// (`EA_MemCopy`) and added again; a resident one is moved there with
/// `SND_BankGetSize`/`SND_BankMove`), kind 1 hands the raw data over; the
/// owner is told through vtable `+0x28` (failures with -1 / 2), the four
/// rings advance and the next request starts (`SndLoadQueue_StartNext`).
/// A failed read (`IsDone < 0`) ends the request
/// (`SndLoadQueue_FinishCurrent(self, 0)`).
///
/// The body keeps the original's block structure (every cycle charge, the
/// ring reads written out at each use, the scratch registers each block
/// leaves), with the calls through the call protocol.
pub fn snd_load_queue_update(c: &mut Cpu) {
    guest(c, |c| {
        'b_28b0d4: {
            c.cycles += 10;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            if c.g[V0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_28b0d4;
            } else {
                'b_28ab4c: {
                    'b_28ab38: {
                        c.cycles += 4;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1b4));
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1b8));
                        let t = c.g[V1][0] != c.g[V0][0];
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1ac));
                        if t {
                            break 'b_28ab38;
                        } else {
                            c.cycles += 2;
                            let t = true;
                            c.g[S1][0] = 0xffffffffffffffff;
                            if t {
                                break 'b_28ab4c;
                            } else {
                                break 'b_28ab38;
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                    break 'b_28ab4c;
                }
                'b_28b0c8: {
                    'b_28b028: {
                        'b_28b01c: {
                            'b_28aeb8: {
                                c.cycles += 3;
                                c.g[V0][0] = 0x1;
                                let t = c.g[S1][0] == c.g[V0][0];
                                c.g[V0][0] = ((c.g[S1][0] as i64) < 2i64) as u64;
                                if t {
                                    break 'b_28aeb8;
                                } else {
                                    'b_28ab78: {
                                        'b_28ab70: {
                                            c.cycles += 2;
                                            if c.g[V0][0] == 0u64 {
                                                c.g[V0][0] = 0x2;
                                                break 'b_28ab70;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S1][0] == 0u64;

                                                if t {
                                                    break 'b_28ab78;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.lq(
                                                        16,
                                                        (c.g[SP][0] as u32).wrapping_add(0x50),
                                                    );
                                                    if t {
                                                        break 'b_28b0d4;
                                                    } else {
                                                        break 'b_28ab70;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        if c.g[S1][0] != c.g[V0][0] {
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                            break 'b_28b0d4;
                                        } else {
                                            break 'b_28ab78;
                                        }
                                    }
                                    c.cycles += 5;
                                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                    call_ptr(c, 0x003df980, 0x0028ab80)?;
                                    c.g[V1][0] = c.g[V0][0];
                                    if c.g[V1][0] == 0u64 {
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        break 'b_28b0d4;
                                    } else {
                                        'b_28aea8: {
                                            'b_28aea4: {
                                                c.cycles += 2;
                                                let t = (c.g[V1][0] as i64) <= 0;
                                                c.g[V0][0] = 0x1;
                                                if t {
                                                    break 'b_28aea4;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = c.g[V1][0] != c.g[V0][0];
                                                    c.g[A0][0] = c.g[S0][0];
                                                    if t {
                                                        break 'b_28aea8;
                                                    } else {
                                                        'b_28ae1c: {
                                                            c.cycles += 9;
                                                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                                            c.g[A1][0] = c.g[SP][0];
                                                            c.sw(c.g[SP][0] as u32, 0u64);
                                                            c.g[A2][0] = c.g[SP][0] | 0x4;
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                0u64,
                                                            );
                                                            call_ptr(c, 0x003df9d8, 0x0028abb4)?;
                                                            c.g[V1][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x4));
                                                            let t = (c.g[V1][0] as i64) <= 0;
                                                            c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                                                            if t {
                                                                break 'b_28ae1c;
                                                            } else {
                                                                'b_28ae0c: {
                                                                    'b_28acf8: {
                                                                        c.cycles += 5;
                                                                        c.g[A0][0] = c.g[S0][0];
                                                                        call_ptr(
                                                                            c, 0x003b6098,
                                                                            0x0028abc8,
                                                                        )?;
                                                                        c.g[V1][0] = 0x7;
                                                                        let t = c.g[V0][0]
                                                                            == c.g[V1][0];
                                                                        c.g[A0][0] =
                                                                            c.lw(c.g[S0][0] as u32);
                                                                        if t {
                                                                            break 'b_28acf8;
                                                                        } else {
                                                                            'b_28ac14: {
                                                                                'b_28ac00: {
                                                                                    c.cycles += 9;
                                                                                    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18c));
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x003b6300,
                                                                                        0x0028abdc,
                                                                                    )?;
                                                                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1d4));
                                                                                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x194));
                                                                                    c.g[V0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x18));
                                                                                    c.g[T1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1c));
                                                                                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x198));
                                                                                    let t = c.g[A1]
                                                                                        [0]
                                                                                        != c.g[A0]
                                                                                            [0];
                                                                                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                    if t {
                                                                                        break 'b_28ac00;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t =
                                                                                            true;
                                                                                        c.g[A1][0] = 0xffffffffffffffff;
                                                                                        if t {
                                                                                            break 'b_28ac14;
                                                                                        } else {
                                                                                            break 'b_28ac00;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 5;
                                                                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                                                                c.g[V0][0] =
                                                                                    sx((c.g[V0][0]
                                                                                        as u32)
                                                                                        << 2);
                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                c.g[A1][0] = c
                                                                                    .lw(c.g[V0][0]
                                                                                        as u32);
                                                                                break 'b_28ac14;
                                                                            }
                                                                            'b_28ac44: {
                                                                                'b_28ac30: {
                                                                                    c.cycles += 5;
                                                                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c4));
                                                                                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1bc));
                                                                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c8));
                                                                                    let t = c.g[V1]
                                                                                        [0]
                                                                                        != c.g[V0]
                                                                                            [0];
                                                                                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                    if t {
                                                                                        break 'b_28ac30;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t =
                                                                                            true;
                                                                                        c.g[A3][0] = 0xffffffffffffffff;
                                                                                        if t {
                                                                                            break 'b_28ac44;
                                                                                        } else {
                                                                                            break 'b_28ac30;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 5;
                                                                                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                                                                                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                                                                c.g[V0][0] =
                                                                                    sx((c.g[V0][0]
                                                                                        as u32)
                                                                                        << 2);
                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                c.g[A3][0] = c
                                                                                    .lw(c.g[V0][0]
                                                                                        as u32);
                                                                                break 'b_28ac44;
                                                                            }
                                                                            'b_28aca8: {
                                                                                'b_28ac94: {
                                                                                    c.cycles += 18;
                                                                                    c.g[V0][0] = c
                                                                                        .lw(
                                                                                        c.g[T1][0]
                                                                                            as u32,
                                                                                    );
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        as u32;
                                                                                    c.g[A0][0] =
                                                                                        c.g[T0][0];
                                                                                    call_ptr(
                                                                                        c, t,
                                                                                        0x0028ac50,
                                                                                    )?;
                                                                                    c.g[S2][0] =
                                                                                        c.g[V0][0];
                                                                                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                    c.g[A1][0] = c
                                                                                        .lw(
                                                                                        c.g[SP][0]
                                                                                            as u32,
                                                                                    );
                                                                                    c.g[A0][0] =
                                                                                        c.g[S2][0];
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x003e6574,
                                                                                        0x0028ac64,
                                                                                    )?;
                                                                                    c.g[A0][0] =
                                                                                        c.g[S0][0];
                                                                                    c.g[A1][0] =
                                                                                        c.g[S2][0];
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x003b6098,
                                                                                        0x0028ac70,
                                                                                    )?;
                                                                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1d4));
                                                                                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x194));
                                                                                    c.g[V0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                                                                                    c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2c));
                                                                                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x198));
                                                                                    let t = c.g[A1]
                                                                                        [0]
                                                                                        != c.g[A0]
                                                                                            [0];
                                                                                    c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                    if t {
                                                                                        break 'b_28ac94;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t =
                                                                                            true;
                                                                                        c.g[A1][0] = 0xffffffffffffffff;
                                                                                        if t {
                                                                                            break 'b_28aca8;
                                                                                        } else {
                                                                                            break 'b_28ac94;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 5;
                                                                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                                                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                                                                c.g[V0][0] =
                                                                                    sx((c.g[V0][0]
                                                                                        as u32)
                                                                                        << 2);
                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                c.g[A1][0] = c
                                                                                    .lw(c.g[V0][0]
                                                                                        as u32);
                                                                                break 'b_28aca8;
                                                                            }
                                                                            'b_28acd4: {
                                                                                'b_28acc0: {
                                                                                    c.cycles += 4;
                                                                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1a4));
                                                                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1a8));
                                                                                    let t = c.g[V1]
                                                                                        [0]
                                                                                        != c.g[V0]
                                                                                            [0];
                                                                                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x19c));
                                                                                    if t {
                                                                                        break 'b_28acc0;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t =
                                                                                            true;
                                                                                        c.g[V0][0] = 0xffffffffffffffff;
                                                                                        if t {
                                                                                            break 'b_28acd4;
                                                                                        } else {
                                                                                            break 'b_28acc0;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 5;
                                                                                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                                                                                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                                                                c.g[V0][0] =
                                                                                    sx((c.g[V0][0]
                                                                                        as u32)
                                                                                        << 2);
                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                c.g[V0][0] = c
                                                                                    .lw(c.g[V0][0]
                                                                                        as u32);
                                                                                break 'b_28acd4;
                                                                            }
                                                                            c.cycles += 9;
                                                                            c.g[T0][0] =
                                                                                sx((c.g[V0][0]
                                                                                    as u32)
                                                                                    << 6);
                                                                            c.g[A0][0] = c.g[A3][0];
                                                                            c.g[V0][0] = c
                                                                                .lw(c.g[A2][0]
                                                                                    as u32);
                                                                            c.g[T0][0] =
                                                                                sx((c.g[T0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0xc,
                                                                                    ));
                                                                            c.g[T2][0] = c.lw((c.g
                                                                                [SP][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                            c.g[T0][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[T0][0]
                                                                                            as u32,
                                                                                    ));
                                                                            c.g[A2][0] = c
                                                                                .lw(c.g[S0][0]
                                                                                    as u32);
                                                                            let t = true;
                                                                            c.g[T1][0] = c.g[S2][0];
                                                                            if t {
                                                                                break 'b_28ae0c;
                                                                            } else {
                                                                                break 'b_28acf8;
                                                                            }
                                                                        }
                                                                    }
                                                                    'b_28ad3c: {
                                                                        'b_28ad28: {
                                                                            c.cycles += 10;
                                                                            c.g[S1][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x18c,
                                                                                    ));
                                                                            call_ptr(
                                                                                c, 0x003b6528,
                                                                                0x0028ad00,
                                                                            )?;
                                                                            c.g[S3][0] = c.g[V0][0];
                                                                            c.g[A1][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x194,
                                                                                ));
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1d4,
                                                                                ));
                                                                            c.g[A0][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x198,
                                                                                ));
                                                                            c.g[V1][0] = c.lh((c.g
                                                                                [V0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x18,
                                                                                ));
                                                                            c.g[T0][0] =
                                                                                sx((c.g[V0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x1c,
                                                                                    ));
                                                                            let t = c.g[A1][0]
                                                                                != c.g[A0][0];
                                                                            c.g[A2][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[V1][0]
                                                                                            as u32,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_28ad28;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = true;
                                                                                c.g[A1][0] = 0xffffffffffffffff;
                                                                                if t {
                                                                                    break 'b_28ad3c;
                                                                                } else {
                                                                                    break 'b_28ad28;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 5;
                                                                        c.g[V0][0] = c
                                                                            .lw((c.g[S1][0]
                                                                                as u32)
                                                                                .wrapping_add(0xc));
                                                                        c.g[V1][0] = c
                                                                            .lw((c.g[S1][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V1][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[A1][0] =
                                                                            c.lw(c.g[V0][0] as u32);
                                                                        break 'b_28ad3c;
                                                                    }
                                                                    'b_28ad68: {
                                                                        'b_28ad54: {
                                                                            c.cycles += 4;
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1c4,
                                                                                ));
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1c8,
                                                                                ));
                                                                            let t = c.g[V1][0]
                                                                                != c.g[V0][0];
                                                                            c.g[A0][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x1bc,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_28ad54;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = true;
                                                                                c.g[A3][0] = 0xffffffffffffffff;
                                                                                if t {
                                                                                    break 'b_28ad68;
                                                                                } else {
                                                                                    break 'b_28ad54;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 5;
                                                                        c.g[V0][0] = c
                                                                            .lw((c.g[A0][0]
                                                                                as u32)
                                                                                .wrapping_add(0xc));
                                                                        c.g[V1][0] = c
                                                                            .lw((c.g[A0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V1][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[A3][0] =
                                                                            c.lw(c.g[V0][0] as u32);
                                                                        break 'b_28ad68;
                                                                    }
                                                                    'b_28adc0: {
                                                                        'b_28adac: {
                                                                            c.cycles += 15;
                                                                            c.g[A0][0] = c.g[A2][0];
                                                                            c.g[V0][0] = c
                                                                                .lw(c.g[T0][0]
                                                                                    as u32);
                                                                            let t =
                                                                                c.g[V0][0] as u32;
                                                                            c.g[A2][0] = c.g[S3][0];
                                                                            call_ptr(
                                                                                c, t, 0x0028ad78,
                                                                            )?;
                                                                            c.g[S2][0] = c.g[V0][0];
                                                                            c.g[A1][0] = c
                                                                                .lw(c.g[S0][0]
                                                                                    as u32);
                                                                            c.g[A0][0] = c.g[S2][0];
                                                                            call_ptr(
                                                                                c, 0x003b6548,
                                                                                0x0028ad88,
                                                                            )?;
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1d4,
                                                                                ));
                                                                            c.g[A1][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x194,
                                                                                ));
                                                                            c.g[V0][0] = c.lh((c.g
                                                                                [V1][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x28,
                                                                                ));
                                                                            c.g[A2][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x2c,
                                                                                    ));
                                                                            c.g[A0][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x198,
                                                                                ));
                                                                            let t = c.g[A1][0]
                                                                                != c.g[A0][0];
                                                                            c.g[A3][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[V0][0]
                                                                                            as u32,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_28adac;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = true;
                                                                                c.g[A1][0] = 0xffffffffffffffff;
                                                                                if t {
                                                                                    break 'b_28adc0;
                                                                                } else {
                                                                                    break 'b_28adac;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 5;
                                                                        c.g[V0][0] = c
                                                                            .lw((c.g[S1][0]
                                                                                as u32)
                                                                                .wrapping_add(0xc));
                                                                        c.g[V1][0] = c
                                                                            .lw((c.g[S1][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V1][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[A1][0] =
                                                                            c.lw(c.g[V0][0] as u32);
                                                                        break 'b_28adc0;
                                                                    }
                                                                    'b_28adec: {
                                                                        'b_28add8: {
                                                                            c.cycles += 4;
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1a4,
                                                                                ));
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [S0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1a8,
                                                                                ));
                                                                            let t = c.g[V1][0]
                                                                                != c.g[V0][0];
                                                                            c.g[A0][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x19c,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_28add8;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = true;
                                                                                c.g[V0][0] = 0xffffffffffffffff;
                                                                                if t {
                                                                                    break 'b_28adec;
                                                                                } else {
                                                                                    break 'b_28add8;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 5;
                                                                        c.g[V0][0] = c
                                                                            .lw((c.g[A0][0]
                                                                                as u32)
                                                                                .wrapping_add(0xc));
                                                                        c.g[V1][0] = c
                                                                            .lw((c.g[A0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V1][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[V0][0] =
                                                                            c.lw(c.g[V0][0] as u32);
                                                                        break 'b_28adec;
                                                                    }
                                                                    c.cycles += 8;
                                                                    c.g[T0][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        << 6);
                                                                    c.g[A0][0] = c.g[A3][0];
                                                                    c.g[V0][0] =
                                                                        c.lw(c.g[A2][0] as u32);
                                                                    c.g[T0][0] = sx((c.g[T0][0]
                                                                        as u32)
                                                                        .wrapping_add(0xc));
                                                                    c.g[A2][0] =
                                                                        c.lw(c.g[S0][0] as u32);
                                                                    c.g[T0][0] = sx((c.g[S0][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[T0][0] as u32,
                                                                        ));
                                                                    c.g[T1][0] = c.g[S2][0];
                                                                    c.g[T2][0] = c.g[S3][0];
                                                                    break 'b_28ae0c;
                                                                }
                                                                c.cycles += 4;
                                                                let t = c.g[V0][0] as u32;
                                                                c.g[A3][0] = 0u64;
                                                                call_ptr(c, t, 0x0028ae14)?;
                                                                let t = true;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x194));
                                                                if t {
                                                                    break 'b_28b028;
                                                                } else {
                                                                    break 'b_28ae1c;
                                                                }
                                                            }
                                                        }
                                                        'b_28ae58: {
                                                            'b_28ae44: {
                                                                c.cycles += 8;
                                                                c.g[A0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x1d4));
                                                                c.g[A2][0] = sx((c.g[S0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x18c));
                                                                c.g[A1][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x194));
                                                                c.g[V0][0] = c
                                                                    .lh((c.g[A0][0] as u32)
                                                                        .wrapping_add(0x28));
                                                                c.g[A3][0] = sx((c.g[A0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x2c));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x198));
                                                                let t = c.g[A1][0] != c.g[V1][0];
                                                                c.g[A0][0] = sx((c.g[S0][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                if t {
                                                                    break 'b_28ae44;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t = true;
                                                                    c.g[A1][0] = 0xffffffffffffffff;
                                                                    if t {
                                                                        break 'b_28ae58;
                                                                    } else {
                                                                        break 'b_28ae44;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 5;
                                                            c.g[V0][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0xc));
                                                            c.g[V1][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[V1][0] as u32));
                                                            c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                                            break 'b_28ae58;
                                                        }
                                                        'b_28ae84: {
                                                            'b_28ae70: {
                                                                c.cycles += 4;
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x1a4));
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x1a8));
                                                                let t = c.g[V1][0] != c.g[V0][0];
                                                                c.g[A2][0] = sx((c.g[S0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x19c));
                                                                if t {
                                                                    break 'b_28ae70;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t = true;
                                                                    c.g[V0][0] = 0xffffffffffffffff;
                                                                    if t {
                                                                        break 'b_28ae84;
                                                                    } else {
                                                                        break 'b_28ae70;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 5;
                                                            c.g[V0][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0xc));
                                                            c.g[V1][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[V1][0] as u32));
                                                            c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                                            break 'b_28ae84;
                                                        }
                                                        c.cycles += 8;
                                                        c.g[T0][0] = sx((c.g[V0][0] as u32) << 6);
                                                        c.g[A2][0] = 0xffffffffffffffff;
                                                        c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                                                        c.g[T0][0] =
                                                            sx((c.g[T0][0] as u32)
                                                                .wrapping_add(0xc));
                                                        c.g[T0][0] = sx((c.g[S0][0] as u32)
                                                            .wrapping_add(c.g[T0][0] as u32));
                                                        c.g[A3][0] = 0x2;
                                                        let t = true;
                                                        c.g[T1][0] = 0u64;
                                                        if t {
                                                            break 'b_28b01c;
                                                        } else {
                                                            break 'b_28aea4;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[A0][0] = c.g[S0][0];
                                            break 'b_28aea8;
                                        }
                                        c.cycles += 4;
                                        c.g[A1][0] = 0u64;
                                        Callee {
                                            addr: 0x00289df0,
                                            f: ee::s07::SndLoadQueue_FinishCurrent,
                                        }
                                        .call(c, 0x0028aeb0)?;
                                        let t = true;
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        if t {
                                            break 'b_28b0d4;
                                        } else {
                                            break 'b_28aeb8;
                                        }
                                    }
                                }
                            }
                            c.cycles += 4;
                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                            call_ptr(c, 0x003df980, 0x0028aec0)?;
                            if c.g[V0][0] == 0u64 {
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                break 'b_28b0d4;
                            } else {
                                c.cycles += 2;
                                let t = (c.g[V0][0] as i64) <= 0;
                                c.g[A0][0] = c.g[S0][0];
                                if t {
                                    break 'b_28b0c8;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] != c.g[S1][0];
                                    c.g[A1][0] = c.g[SP][0] | 0x8;
                                    if t {
                                        break 'b_28b0c8;
                                    } else {
                                        'b_28af98: {
                                            c.cycles += 8;
                                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                                            c.g[A2][0] = c.g[SP][0] | 0xc;
                                            c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
                                            call_ptr(c, 0x003df9d8, 0x0028aeec)?;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                                            let t = (c.g[V1][0] as i64) <= 0;
                                            c.g[A1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                            if t {
                                                break 'b_28af98;
                                            } else {
                                                'b_28af3c: {
                                                    'b_28af28: {
                                                        c.cycles += 10;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        call_ptr(c, 0x003b6098, 0x0028af00)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1d4));
                                                        c.g[A2][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x18c));
                                                        c.g[A1][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x194));
                                                        c.g[V1][0] = c
                                                            .lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x28));
                                                        c.g[T3][0] =
                                                            sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x2c));
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x198));
                                                        let t = c.g[A1][0] != c.g[A0][0];
                                                        c.g[A3][0] = sx((c.g[S0][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        if t {
                                                            break 'b_28af28;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A1][0] = 0xffffffffffffffff;
                                                            if t {
                                                                break 'b_28af3c;
                                                            } else {
                                                                break 'b_28af28;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 5;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                                                    c.g[V1][0] =
                                                        c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                                    break 'b_28af3c;
                                                }
                                                'b_28af68: {
                                                    'b_28af54: {
                                                        c.cycles += 4;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1a8));
                                                        let t = c.g[V1][0] != c.g[V0][0];
                                                        c.g[A0][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x19c));
                                                        if t {
                                                            break 'b_28af54;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[V0][0] = 0xffffffffffffffff;
                                                            if t {
                                                                break 'b_28af68;
                                                            } else {
                                                                break 'b_28af54;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 5;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                                                    c.g[V1][0] =
                                                        c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                                    break 'b_28af68;
                                                }
                                                c.cycles += 12;
                                                c.g[T0][0] = sx((c.g[V0][0] as u32) << 6);
                                                c.g[A0][0] = c.g[A3][0];
                                                c.g[T0][0] =
                                                    sx((c.g[T0][0] as u32).wrapping_add(0xc));
                                                c.g[T1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                                c.g[T2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                                                c.g[T0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[T0][0] as u32));
                                                c.g[V0][0] = c.lw(c.g[T3][0] as u32);
                                                c.g[A3][0] = 0u64;
                                                let t = c.g[V0][0] as u32;
                                                c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                                                call_ptr(c, t, 0x0028af90)?;
                                                let t = true;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x194));
                                                if t {
                                                    break 'b_28b028;
                                                } else {
                                                    break 'b_28af98;
                                                }
                                            }
                                        }
                                        'b_28afd4: {
                                            'b_28afc0: {
                                                c.cycles += 8;
                                                c.g[A0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x1d4));
                                                c.g[A2][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x18c));
                                                c.g[A1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x194));
                                                c.g[V0][0] =
                                                    c.lh((c.g[A0][0] as u32).wrapping_add(0x28));
                                                c.g[A3][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x2c));
                                                c.g[V1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x198));
                                                let t = c.g[A1][0] != c.g[V1][0];
                                                c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                if t {
                                                    break 'b_28afc0;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[A1][0] = 0xffffffffffffffff;
                                                    if t {
                                                        break 'b_28afd4;
                                                    } else {
                                                        break 'b_28afc0;
                                                    }
                                                }
                                            }
                                            c.cycles += 5;
                                            c.g[V0][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                                            c.g[V1][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                            break 'b_28afd4;
                                        }
                                        'b_28b000: {
                                            'b_28afec: {
                                                c.cycles += 4;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x1a4));
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x1a8));
                                                let t = c.g[V1][0] != c.g[V0][0];
                                                c.g[A2][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x19c));
                                                if t {
                                                    break 'b_28afec;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] = 0xffffffffffffffff;
                                                    if t {
                                                        break 'b_28b000;
                                                    } else {
                                                        break 'b_28afec;
                                                    }
                                                }
                                            }
                                            c.cycles += 5;
                                            c.g[V0][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                                            c.g[V1][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                            break 'b_28b000;
                                        }
                                        c.cycles += 7;
                                        c.g[T0][0] = sx((c.g[V0][0] as u32) << 6);
                                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0xc));
                                        c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                                        c.g[T0][0] =
                                            sx((c.g[S0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                                        c.g[A2][0] = 0xffffffffffffffff;
                                        c.g[A3][0] = 0x2;
                                        break 'b_28b01c;
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        let t = c.g[V0][0] as u32;
                        c.g[T2][0] = 0u64;
                        call_ptr(c, t, 0x0028b024)?;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x194));
                        break 'b_28b028;
                    }
                    'b_28b04c: {
                        c.cycles += 3;
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x198));
                        let t = c.g[V0][0] == c.g[A0][0];
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
                        if t {
                            break 'b_28b04c;
                        } else {
                            c.cycles += 6;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18c));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x198), c.g[V0][0]);
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] == 0u64 {
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x198), 0u64);
                                break 'b_28b04c;
                            } else {
                                break 'b_28b04c;
                            }
                        }
                    }
                    'b_28b070: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1a4));
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1a8));
                        let t = c.g[V0][0] == c.g[A0][0];
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_28b070;
                        } else {
                            c.cycles += 5;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x19c));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x1a8), c.g[V0][0]);
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] == 0u64 {
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x1a8), 0u64);
                                break 'b_28b070;
                            } else {
                                break 'b_28b070;
                            }
                        }
                    }
                    'b_28b094: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1b4));
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1b8));
                        let t = c.g[V0][0] == c.g[A0][0];
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_28b094;
                        } else {
                            c.cycles += 5;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1ac));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x1b8), c.g[V0][0]);
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] == 0u64 {
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x1b8), 0u64);
                                break 'b_28b094;
                            } else {
                                break 'b_28b094;
                            }
                        }
                    }
                    'b_28b0b8: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c4));
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c8));
                        let t = c.g[V0][0] == c.g[A0][0];
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_28b0b8;
                        } else {
                            c.cycles += 5;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1bc));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x1c8), c.g[V0][0]);
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] == 0u64 {
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x1c8), 0u64);
                                break 'b_28b0b8;
                            } else {
                                break 'b_28b0b8;
                            }
                        }
                    }
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0028a298,
                        f: ee::s07::SndLoadQueue_StartNext,
                    }
                    .call(c, 0x0028b0c0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        break 'b_28b0d4;
                    } else {
                        break 'b_28b0c8;
                    }
                }
                c.cycles += 3;
                c.g[A1][0] = 0u64;
                Callee {
                    addr: 0x00289df0,
                    f: ee::s07::SndLoadQueue_FinishCurrent,
                }
                .call(c, 0x0028b0d0)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_28b0d4;
            }
        }
        c.cycles += 6;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        return Ok(());
    })
}






/// `void SndBank_Load(Bank* self, char* file, int align)` (the C++ `cBankInstance_Load`): unloads the bank, loads its data from disc (by allocation location: heap, preloaded buffer or stream memory), registers it with the sound driver and copies the header, then records the filename.
/// Transcribed from the generated body (registers, cycles and call order kept).
#[allow(
    unused_variables,
    unused_assignments,
    unreachable_code,
    unused_parens,
    unused_mut
)]
pub fn snd_bank_load(c: &mut Cpu) {
    ssx3_ee_rt::prof::enter(c, 0x0028b320);
    'b_28b508: {
        'b_28b3ec: {
            'b_28b3c4: {
                c.cycles += 18;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S0][0] = c.g[A0][0];
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S2][0] = c.g[A2][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S3][0] = c.g[A1][0];
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                c.g[RA][0] = sx(0x0028b350);
                c.g[S1][0] = 0u64;
                c.pc = 0x0028b528;
                ee::s07::f_0028b528(c);
                if c.pc != 0x0028b350 {
                    return;
                }
                c.g[RA][0] = sx(0x0028b358);
                c.g[A0][0] = c.g[S0][0];
                c.pc = 0x0028b2d0;
                ee::s07::f_0028b2d0(c);
                if c.pc != 0x0028b358 {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = 0x1;
                let t = c.g[V1][0] == c.g[V0][0];
                c.sw((c.g[SP][0] as u32), 0u64);
                if t {
                    break 'b_28b3c4;
                } else {
                    'b_28b3a8: {
                        'b_28b3a0: {
                            'b_28b394: {
                                'b_28b384: {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = 0x2;
                                    if t {
                                        break 'b_28b384;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] == 0u64;
                                        c.g[A2][0] = c.g[S2][0];
                                        if t {
                                            break 'b_28b394;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                            if t {
                                                break 'b_28b3ec;
                                            } else {
                                                break 'b_28b384;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[A0][0] = c.g[S3][0];
                                if t {
                                    break 'b_28b3a0;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    if t {
                                        break 'b_28b3ec;
                                    } else {
                                        break 'b_28b394;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[A0][0] = c.g[S3][0];
                            let t = true;
                            c.g[A1][0] = c.g[SP][0];
                            if t {
                                break 'b_28b3a8;
                            } else {
                                break 'b_28b3a0;
                            }
                        }
                        c.cycles += 2;
                        c.g[A1][0] = c.g[SP][0];
                        c.g[A2][0] = 0x100;
                        break 'b_28b3a8;
                    }
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x0028b3b0);
                    c.pc = 0x003e1a70;
                    call_indirect(c, 0x003e1a70);
                    if c.pc != 0x0028b3b0 {
                        return;
                    }
                    c.g[S1][0] = c.g[V0][0];
                    if c.g[S1][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                        break 'b_28b508;
                    } else {
                        c.cycles += 2;
                        let t = true;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        if t {
                            break 'b_28b3ec;
                        } else {
                            break 'b_28b3c4;
                        }
                    }
                }
            }
            c.cycles += 6;
            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x0028b3d4);
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
            c.pc = 0x003e1bb8;
            call_indirect(c, 0x003e1bb8);
            if c.pc != 0x0028b3d4 {
                return;
            }
            if c.g[V0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                break 'b_28b508;
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.sw((c.g[SP][0] as u32), c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                break 'b_28b3ec;
            }
        }
        'b_28b420: {
            c.cycles += 3;
            c.g[S4][0] = 0x2;
            if c.g[V0][0] != c.g[S4][0] {
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                break 'b_28b420;
            } else {
                c.cycles += 10;
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x524));
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d8));
                c.g[A2][0] = c.lw((c.g[V0][0] as u32));
                c.g[V1][0] = c.lw((c.g[A2][0] as u32));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x30));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x0028b41c);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add((c.g[A0][0] as u32)));
                c.pc = t;
                call_indirect(c, t);
                if c.pc != 0x0028b41c {
                    return;
                }
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                break 'b_28b420;
            }
        }
        'b_28b4d8: {
            'b_28b4c0: {
                'b_28b4b8: {
                    'b_28b4b4: {
                        'b_28b4a0: {
                            'b_28b448: {
                                c.cycles += 6;
                                c.g[RA][0] = sx(0x0028b428);
                                c.g[A1][0] = c.g[S1][0];
                                c.pc = 0x003b6098;
                                call_indirect(c, 0x003b6098);
                                if c.pc != 0x0028b428 {
                                    return;
                                }
                                c.g[V1][0] = c.g[V0][0];
                                c.g[V0][0] = 0x7;
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[V0][0] = 0x8;
                                if t {
                                    break 'b_28b448;
                                } else {
                                    c.cycles += 2;
                                    if c.g[V1][0] == c.g[V0][0] {
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                        break 'b_28b4a0;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                        if t {
                                            break 'b_28b4c0;
                                        } else {
                                            break 'b_28b448;
                                        }
                                    }
                                }
                            }
                            'b_28b474: {
                                c.cycles += 6;
                                c.g[RA][0] = sx(0x0028b450);
                                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.pc = 0x003b6528;
                                call_indirect(c, 0x003b6528);
                                if c.pc != 0x0028b450 {
                                    return;
                                }
                                c.g[S2][0] = c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                let t = c.g[V0][0] != c.g[S4][0];
                                c.g[A2][0] = 0u64;
                                if t {
                                    break 'b_28b474;
                                } else {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                                    c.g[RA][0] = sx(0x0028b46c);
                                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.pc = 0x003b6548;
                                    call_indirect(c, 0x003b6548);
                                    if c.pc != 0x0028b46c {
                                        return;
                                    }
                                    let t = true;
                                    c.g[V0][0] = 0x1;
                                    if t {
                                        break 'b_28b4b8;
                                    } else {
                                        break 'b_28b474;
                                    }
                                }
                            }
                            c.cycles += 11;
                            c.g[A0][0] = c.g[S3][0];
                            c.g[RA][0] = sx(0x0028b480);
                            c.g[A1][0] = c.g[S2][0];
                            c.pc = 0x00252fa0;
                            call_indirect(c, 0x00252fa0);
                            if c.pc != 0x0028b480 {
                                return;
                            }
                            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x0028b490);
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                            c.pc = 0x003b6548;
                            call_indirect(c, 0x003b6548);
                            if c.pc != 0x0028b490 {
                                return;
                            }
                            c.g[RA][0] = sx(0x0028b498);
                            c.g[A0][0] = c.g[S1][0];
                            c.pc = 0x002523a8;
                            call_indirect(c, 0x002523a8);
                            if c.pc != 0x0028b498 {
                                return;
                            }
                            let t = true;
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[S2][0]);
                            if t {
                                break 'b_28b4b4;
                            } else {
                                break 'b_28b4a0;
                            }
                        }
                        c.cycles += 2;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V0][0] = 0x1;
                        if t {
                            break 'b_28b4b8;
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                            break 'b_28b4b4;
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    break 'b_28b4b8;
                }
                c.cycles += 2;
                let t = true;
                c.sw((c.g[S0][0] as u32), c.g[V0][0]);
                if t {
                    break 'b_28b4d8;
                } else {
                    break 'b_28b4c0;
                }
            }
            c.cycles += 3;
            c.g[V0][0] = 0x1;
            if c.g[V1][0] == c.g[V0][0] {
                c.sw((c.g[S0][0] as u32), 0u64);
                break 'b_28b4d8;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0028b4d4);
                c.g[A0][0] = c.g[S1][0];
                c.pc = 0x002523a8;
                call_indirect(c, 0x002523a8);
                if c.pc != 0x0028b4d4 {
                    return;
                }
                c.sw((c.g[S0][0] as u32), 0u64);
                break 'b_28b4d8;
            }
        }
        c.cycles += 12;
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x524));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1d8));
        c.g[A1][0] = c.lw((c.g[V1][0] as u32));
        c.g[V0][0] = c.lw((c.g[A1][0] as u32));
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x38));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3c));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0028b4f8);
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add((c.g[A0][0] as u32)));
        c.pc = t;
        call_indirect(c, t);
        if c.pc != 0x0028b4f8 {
            return;
        }
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = sx(0x0028b504);
        c.g[A1][0] = c.g[S3][0];
        c.pc = 0x004166f4;
        call_indirect(c, 0x004166f4);
        if c.pc != 0x0028b504 {
            return;
        }
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
        break 'b_28b508;
    }
    c.cycles += 7;
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
    c.pc = t;
    return;
}
















#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;


    pub(crate) use crate::game::sound::soundsys::tests::oc749_install;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;









    use ssx3_ee as ee;






    // ------------------------------------------------------------------- audio






    // ------------------------------------------------------------------
    // Sound.


    // ---- SndLoadQueue_Update (0x28aaf8) ----

    pub(crate) mod load_queue {
        const B: u32 = 0x00b0_0000;
        pub const QUEUE: u32 = B;
        pub const RINGS: u32 = B + 0x400;
        pub const FILES: u32 = B + 0x800;
        pub const BUF: u32 = B + 0x1000;
        /// `AsyncFile` handle table: count (0x519bf0) and table pointer
        /// (0x450c34, 0x30-byte entries: +0 handle, +0x8 size, +0x10
        /// error, +0x1c pending request, +0x2c end).
        pub const FILE_COUNT: u32 = 0x0051_9bf0;
        pub const FILE_TABLE: u32 = 0x0045_0c34;
    }

    /// A queue that is idle, or running a request of kind 0..3 or none;
    /// rings holding one entry or empty; a handle that is unknown (the read
    /// failed), still pending, or done with no data or a small zeroed
    /// buffer; the owner's allocate/notify slots are fakes. The mutex and
    /// thread syscalls land in the fakes too. One-entry rings keep
    /// `SndLoadQueue_StartNext` from opening another file.
    pub(crate) fn snd_load_queue_update_setup(c: &mut Cpu, seed: u32) {
        use load_queue::*;
        let mut r = machine(c, seed, 0x0028_aaf8, 6);
        let slot = r.next_u32() % 4;
        let handle = 0x100 | slot;
        c.bus
            .write32(QUEUE, if seed % 7 == 0 { 0x1ff } else { handle });
        c.bus.write32(QUEUE + 4, (seed % 9 != 0) as u32);
        // Rings: +0x18c ids, +0x19c name slots, +0x1ac kinds, +0x1bc params.
        for (i, off) in [0x18cu32, 0x19c, 0x1ac, 0x1bc].into_iter().enumerate() {
            let data = RINGS + 0x40 * i as u32;
            let empty = match off {
                0x1ac => seed % 11 == 0,
                0x18c => false,
                _ => r.next_u32() % 4 == 0,
            };
            c.bus.write32(QUEUE + off, 4);
            c.bus.write32(QUEUE + off + 4, data);
            let tail = r.next_u32() % 4;
            c.bus
                .write32(QUEUE + off + 8, if empty { tail } else { (tail + 1) % 4 });
            c.bus.write32(QUEUE + off + 0xc, tail);
            let value = match off {
                0x1ac => (seed / 2) % 4,
                0x19c => r.next_u32() % 4,
                _ => r.next_u32() % 64,
            };
            c.bus.write32(data + 4 * tail, value);
        }
        fill(c, &mut r, QUEUE + 0xc, 0x40);
        let vt = vtable(c, &mut r, &[0x18, 0x28]);
        c.bus.write32(QUEUE + 0x1d4, vt);
        // The file: pending, or done with 0 or 0x40 bytes.
        c.bus.write32(FILE_COUNT, 4);
        c.bus.write32(FILE_TABLE, FILES);
        let entry = FILES + 0x30 * slot;
        c.bus.write32(entry, handle);
        let size = if (seed / 3) % 4 == 0 { 0x40 } else { 0 };
        c.bus.write32(entry + 0x8, size);
        c.bus.write32(entry + 0x10, 0);
        c.bus.write32(entry + 0x1c, ((seed / 5) % 4 == 0) as u32);
        c.bus.write32(entry + 0x2c, BUF + size);
        c.g[A0][0] = QUEUE as u64;
        c.pc = 0x0028_aaf8;
    }

    #[test]
    fn snd_load_queue_update_matches() {
        check(
            ee::s07::f_0028aaf8__generated,
            snd_load_queue_update,
            300,
            &snd_load_queue_update_setup,
        );
    }

    use crate::difftest::fakes;

    pub(crate) use crate::game::sound::soundsys::tests::oc749_gate;
    pub(crate) use crate::game::sound::soundsys::tests::oc749_res;


    pub(crate) use crate::game::sound::soundsys::tests::OC749_LOAD_SIZE;

    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x200000 and up (clear of the fake log).
    pub(crate) const OC738_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC738_MAGIC: u32 = 0x4f43_3738;

    /// A fake for a callee's override slot, active only on machines that set
    /// the control word (the suite runs its tests in parallel).
    macro_rules! oc738_fake {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC738_CTRL) != OC738_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    oc738_fake!(
        oc738_fake_get_be,
        OC738_PREV_GET_BE,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80
    );

    oc738_fake!(
        oc738_fake_get_interface,
        OC738_PREV_GET_INTERFACE,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58
    );

    oc738_fake!(
        oc738_fake_get_char_id,
        OC738_PREV_GET_CHAR_ID,
        ee::s01::f_0014a080__generated,
        0x0014_a080
    );

    oc738_fake!(
        oc738_fake_event_locked,
        OC738_PREV_EVENT_LOCKED,
        ee::s01::f_00146a70__generated,
        0x0014_6a70
    );

    oc738_fake!(
        oc738_fake_elem_pos,
        OC738_PREV_ELEM_POS,
        ee::s04::f_001e91f8__generated,
        0x001e_91f8
    );

    oc738_fake!(
        oc738_fake_elem_scale,
        OC738_PREV_ELEM_SCALE,
        ee::s04::f_001e9290__generated,
        0x001e_9290
    );

    oc738_fake!(
        oc738_fake_elem_color,
        OC738_PREV_ELEM_COLOR,
        ee::s04::f_001e91a8__generated,
        0x001e_91a8
    );

    oc738_fake!(
        oc738_fake_replay_save_snapshot,
        OC738_PREV_REPLAY_SAVE_SNAPSHOT,
        ee::s07::f_0026f7f8__generated,
        0x0026_f7f8
    );

    oc738_fake!(
        oc738_fake_replay_set_state,
        OC738_PREV_REPLAY_SET_STATE,
        ee::s07::f_0026f4a0__generated,
        0x0026_f4a0
    );

    oc738_fake!(
        oc738_fake_replay_seek,
        OC738_PREV_REPLAY_SEEK,
        ee::s07::f_002702f8__generated,
        0x0027_02f8
    );

    oc738_fake!(
        oc738_fake_replay_step,
        OC738_PREV_REPLAY_STEP,
        ee::s07::f_002703f0__generated,
        0x0027_03f0
    );

    oc738_fake!(
        oc738_fake_replay_instant_cams,
        OC738_PREV_REPLAY_INSTANT_CAMS,
        ee::s07::f_0026ef30__generated,
        0x0026_ef30
    );

    oc738_fake!(
        oc738_fake_replay_cams,
        OC738_PREV_REPLAY_CAMS,
        ee::s07::f_0026ee68__generated,
        0x0026_ee68
    );

    oc738_fake!(
        oc738_fake_audio_instance,
        OC738_PREV_AUDIO_INSTANCE,
        ee::s07::f_0028b180__generated,
        0x0028_b180
    );

    oc738_fake!(
        oc738_fake_audio_replay_begin,
        OC738_PREV_AUDIO_REPLAY_BEGIN,
        ee::s07::f_0028f200__generated,
        0x0028_f200
    );

    oc738_fake!(
        oc738_fake_list_add_choice,
        OC738_PREV_LIST_ADD_CHOICE,
        ee::s07::f_00278e50__generated,
        0x0027_8e50
    );

    oc738_fake!(
        oc738_fake_list_prepare,
        OC738_PREV_LIST_PREPARE,
        ee::s07::f_00278f38__generated,
        0x0027_8f38
    );

    oc738_fake!(
        oc738_fake_list_start,
        OC738_PREV_LIST_START,
        ee::s07::f_00278f68__generated,
        0x0027_8f68
    );

    oc738_fake!(
        oc738_fake_async_load_at,
        OC738_PREV_ASYNC_LOAD_AT,
        ee::s14::f_003df748__generated,
        0x003d_f748
    );

    oc738_fake!(
        oc738_fake_async_load,
        OC738_PREV_ASYNC_LOAD,
        ee::s14::f_003df690__generated,
        0x003d_f690
    );

    /// A fake whose result becomes `$val` when the control word at
    /// `OC738_CTRL + $flag` is non-zero (a result the generic fake cannot
    /// produce: -1, or zero).
    macro_rules! oc738_fake_val {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr, $flag:expr, $val:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC738_CTRL) != OC738_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
                if c.pc == c.g[RA][0] as u32 && c.bus.read32(OC738_CTRL + $flag) != 0 {
                    c.g[V0][0] = $val;
                }
            }
        };
    }

    // `getTrackMedal` returns -1 (no medal).
    oc738_fake_val!(
        oc738_fake_medal,
        OC738_PREV_MEDAL,
        ee::s01::f_00158910__generated,
        0x0015_8910,
        4,
        u64::MAX
    );

    // `cSectionMan_isLoaded` returns 0.
    oc738_fake_val!(
        oc738_fake_is_loaded,
        OC738_PREV_IS_LOADED,
        ee::s05::f_0022d278__generated,
        0x0022_d278,
        8,
        0
    );

    // `IsActiveNISInTransition` returns 0.
    oc738_fake_val!(
        oc738_fake_nis_active,
        OC738_PREV_NIS_ACTIVE,
        ee::s07::f_00279298__generated,
        0x0027_9298,
        0xc,
        0
    );

    oc738_fake!(
        oc738_fake_nis_end_pos,
        OC738_PREV_NIS_END_POS,
        ee::s00::f_00123f38__generated,
        0x0012_3f38
    );

    oc738_fake!(
        oc738_fake_set_focus,
        OC738_PREV_SET_FOCUS,
        ee::s13::f_003a9658__generated,
        0x003a_9658
    );

    oc738_fake!(
        oc738_fake_get_test_focus,
        OC738_PREV_GET_TEST_FOCUS,
        ee::s13::f_003a9770__generated,
        0x003a_9770
    );

    oc738_fake!(
        oc738_fake_get_transition_man,
        OC738_PREV_GET_TRANSITION_MAN,
        ee::s06::f_00230698__generated,
        0x0023_0698
    );

    oc738_fake!(
        oc738_fake_end_transport,
        OC738_PREV_END_TRANSPORT,
        ee::s07::f_0027a9f0__generated,
        0x0027_a9f0
    );

    oc738_fake!(
        oc738_fake_section_activate,
        OC738_PREV_SECTION_ACTIVATE,
        ee::s05::f_0022d088__generated,
        0x0022_d088
    );

    pub(crate) fn oc738_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc738_fake_get_be,
            &OC738_PREV_GET_BE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc738_fake_get_interface,
            &OC738_PREV_GET_INTERFACE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014A080),
            oc738_fake_get_char_id,
            &OC738_PREV_GET_CHAR_ID,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00146A70),
            oc738_fake_event_locked,
            &OC738_PREV_EVENT_LOCKED,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91F8),
            oc738_fake_elem_pos,
            &OC738_PREV_ELEM_POS,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E9290),
            oc738_fake_elem_scale,
            &OC738_PREV_ELEM_SCALE,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91A8),
            oc738_fake_elem_color,
            &OC738_PREV_ELEM_COLOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D278),
            oc738_fake_is_loaded,
            &OC738_PREV_IS_LOADED,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00279298),
            oc738_fake_nis_active,
            &OC738_PREV_NIS_ACTIVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_00123F38),
            oc738_fake_nis_end_pos,
            &OC738_PREV_NIS_END_POS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A9658),
            oc738_fake_set_focus,
            &OC738_PREV_SET_FOCUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A9770),
            oc738_fake_get_test_focus,
            &OC738_PREV_GET_TEST_FOCUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00230698),
            oc738_fake_get_transition_man,
            &OC738_PREV_GET_TRANSITION_MAN,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027A9F0),
            oc738_fake_end_transport,
            &OC738_PREV_END_TRANSPORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D088),
            oc738_fake_section_activate,
            &OC738_PREV_SECTION_ACTIVATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026F7F8),
            oc738_fake_replay_save_snapshot,
            &OC738_PREV_REPLAY_SAVE_SNAPSHOT,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026F4A0),
            oc738_fake_replay_set_state,
            &OC738_PREV_REPLAY_SET_STATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002702F8),
            oc738_fake_replay_seek,
            &OC738_PREV_REPLAY_SEEK,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002703F0),
            oc738_fake_replay_step,
            &OC738_PREV_REPLAY_STEP,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026EF30),
            oc738_fake_replay_instant_cams,
            &OC738_PREV_REPLAY_INSTANT_CAMS,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026EE68),
            oc738_fake_replay_cams,
            &OC738_PREV_REPLAY_CAMS,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            oc738_fake_audio_instance,
            &OC738_PREV_AUDIO_INSTANCE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028F200),
            oc738_fake_audio_replay_begin,
            &OC738_PREV_AUDIO_REPLAY_BEGIN,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278E50),
            oc738_fake_list_add_choice,
            &OC738_PREV_LIST_ADD_CHOICE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278F38),
            oc738_fake_list_prepare,
            &OC738_PREV_LIST_PREPARE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00278F68),
            oc738_fake_list_start,
            &OC738_PREV_LIST_START,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF748),
            oc738_fake_async_load_at,
            &OC738_PREV_ASYNC_LOAD_AT,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF690),
            oc738_fake_async_load,
            &OC738_PREV_ASYNC_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00158910),
            oc738_fake_medal,
            &OC738_PREV_MEDAL,
        );
    }

    /// A scrambled machine with the fakes on and the gp of the game.
    pub(crate) fn oc738_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC738_CTRL, OC738_MAGIC);
        r
    }




    /// `SndBank_Load`: by allocation location (+8: 0 heap, 1 preloaded buffer,
    /// 2 stream memory, 3 none), the file loaders (failing sometimes), the
    /// bank-add result (7: header copy, 8: keep data, other: free) and the two
    /// bank-manager virtual calls.
    #[test]
    fn snd_bank_load_matches() {
        oc749_install();
        fakes::covered(
            ee::s07::f_0028b320__generated,
            snd_bank_load,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x28b320, 2);
                oc749_gate(c, &mut r);
                let this = DATA + 0x100;
                let bank_mgr = DATA + 0x600;
                let p1 = DATA + 0x700;
                let q = DATA + 0x710;
                let vt = DATA + 0x800;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = r.next_u32() as u64;
                c.bus.write32(this + 4, r.next_u32());
                c.bus.write32(this + 8, seed % 4);
                c.bus.write32(this + 0xc, r.next_u32());
                c.bus.write32(this + 0x10, DATA + 0xb00);
                c.bus.write32(this + 0x14, r.next_u32() % 0x1000);
                c.bus.write32(GAME_GP + 0x524, bank_mgr);
                c.bus.write32(bank_mgr + 0x1d8, p1);
                c.bus.write32(p1, q);
                c.bus.write32(q, vt);
                c.bus
                    .write16(vt + 0x30, if r.next_u32() % 2 == 0 { 0 } else { 0x10 });
                c.bus.write32(vt + 0x34, fakes::FAKE);
                c.bus
                    .write16(vt + 0x38, if r.next_u32() % 2 == 0 { 0 } else { 0x20 });
                c.bus.write32(vt + 0x3c, fakes::FAKE + 0x10);
                let data = if r.next_u32() % 6 == 0 {
                    0
                } else {
                    DATA + 0x900
                };
                oc749_res(c, 0x3e1a70, data);
                c.bus.write32(OC749_LOAD_SIZE, r.next_u32() % 0x1000);
                oc749_res(c, 0x3e1bb8, (r.next_u32() % 6 != 0) as u32);
                oc749_res(c, 0x3b6098, [7, 8, 3][(seed as usize / 4) % 3]);
                oc749_res(c, 0x3b6528, r.next_u32() % 0x400);
                oc749_res(c, 0x252fa0, DATA + 0xa00);
            },
        );
    }








    /// The word that arms oc794's callee fakes in a machine's RAM.
    pub(crate) const OC794_CTRL: u32 = DATA + 0x32_0000;

    pub(crate) const OC794_MAGIC: u32 = 0x0794_f4ce;

    pub(crate) static OC794_PREV_NEW: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC794_PREV_ALLOC: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC794_PREV_CTOR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc794_fk_new(c: &mut Cpu) {
        if c.bus.read32(OC794_CTRL) != OC794_MAGIC {
            return fakes::fall_back(c, &OC794_PREV_NEW, ee::s10::f_00317e30__generated);
        }
        fakes::fake_call(c, 0x0031_7e30);
    }

    pub(crate) fn oc794_fk_alloc(c: &mut Cpu) {
        if c.bus.read32(OC794_CTRL) != OC794_MAGIC {
            return fakes::fall_back(c, &OC794_PREV_ALLOC, ee::s10::f_00317d70__generated);
        }
        fakes::fake_call(c, 0x0031_7d70);
    }

    pub(crate) fn oc794_fk_ctor(c: &mut Cpu) {
        if c.bus.read32(OC794_CTRL) != OC794_MAGIC {
            return fakes::fall_back(c, &OC794_PREV_CTOR, ee::s08::f_002b58d0__generated);
        }
        fakes::fake_call(c, 0x002b_58d0);
    }

    /// Hook the gated fakes (once per process) and arm them in this machine.
    pub(crate) fn oc794_arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc794_fk_new,
            &OC794_PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc794_fk_alloc,
            &OC794_PREV_ALLOC,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B58D0),
            oc794_fk_ctor,
            &OC794_PREV_CTOR,
        );
        c.bus.write32(OC794_CTRL, OC794_MAGIC);
    }










}

//! `src/scripter/videngine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Script command queue (a 4-entry ring of 28-byte entries).

// ---------------------------------------------------------------------------
// Movies.

// ---------------------------------------------------------------------------
// Script command queue.

// ---------------------------------------------------------------------------
// `ScriptMovie_Open` (0x002838e8).
//
// `int ScriptMovie_Open(ScriptMovie* self, int file)`: if a movie is already
// open, report 0; otherwise allocate a video object, set up its parameters and
// start playback (0 on failure, 1 on success).

pub fn script_movie_open(c: &mut Cpu) {
    guest(c, |c| {
        'b_283990: {
            'b_283910: {
                c.cycles += 8;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S0][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                let t = c.g[V0][0] == 0u64;
                c.g[S1][0] = c.g[A1][0];
                if t {
                    break 'b_283910;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_283990;
                    } else {
                        break 'b_283910;
                    }
                }
            }
            c.cycles += 25;
            c.g[A1][0] = 0x480000;
            c.g[A2][0] = 0x100;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1fc8));
            c.g[A3][0] = 0u64;
            c.g[RA][0] = sx(0x00283928);
            c.g[A0][0] = 0x44;
            call_ptr(c, 0x00317d70, 0x00283928)?;
            c.g[RA][0] = sx(0x00283930);
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, 0x002533c8, 0x00283930)?;
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            c.g[RA][0] = sx(0x0028393c);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x00253390, 0x0028393c)?;
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            c.g[V0][0] = 0x1;
            c.g[V1][0] = 0x100;
            c.g[A2][0] = 0x9;
            c.sw(c.g[SP][0] as u32, c.g[S1][0]);
            c.g[A1][0] = c.g[SP][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[V1][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x1c), c.g[A2][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
            c.g[RA][0] = sx(0x0028396c);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), 0u64);
            call_ptr(c, 0x002534a8, 0x0028396c)?;
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'b_283990;
            } else {
                'b_28398c: {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    if c.g[A0][0] == 0u64 {
                        c.sw(c.g[S0][0] as u32, 0u64);
                        break 'b_28398c;
                    } else {
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x00283988);
                        c.g[A1][0] = 0x3;
                        call_ptr(c, 0x00253418, 0x00283988)?;
                        c.sw(c.g[S0][0] as u32, 0u64);
                        break 'b_28398c;
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = 0u64;
                break 'b_283990;
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        Ok(())
    })
}

pub(crate) mod script_movie {}

// ---------------------------------------------------------------------------
// ScriptMovie_Update (0x283aa0)

/// `ScriptMovie_Start` (0x2839a8, `cVidEngine_PlayVideo`): with no movie
/// player returns 0, and 1 when one is already playing. Otherwise it starts
/// the player, pushes the pause state (10) on the pause stack, saves the TV
/// display format, moves the cut-scene manager to regular mode (remembering
/// whether it had to) and pauses the SFX. Returns 1.
pub fn script_movie_start(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save(c, 16, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        let movie = c.g[S0][0] as u32;
        c.g[A0][0] = Addr(movie).lw(c);
        c.g[V0][0] = 0;
        if c.g[A0][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = Addr(movie).off(0x4).lw(c);
            let playing = c.g[V0][0] != 0;
            c.g[V0][0] = 1;
            if !playing {
                start_movie(c)?;
            }
        }
        c.cycles += 4;
        frame.restore(c, 16, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

/// The starting half of [`script_movie_start`]: the player is in `a0` and
/// `s0` is the movie object.
pub(crate) fn start_movie(c: &mut Cpu) -> Flow {
    let movie = c.g[S0][0] as u32;
    let gp = c.g[GP][0] as u32;
    c.cycles += 23;
    call_ptr(c, 0x0025_3860, 0x0028_39d8)?;
    c.g[A1][0] = Addr(gp.wrapping_sub(0x69c)).lw(c);
    c.g[V1][0] = 0x530000;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x66e8));
    c.g[A3][0] = 1;
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
    let playing_flag = c.g[A3][0];
    Addr(movie).off(0x4).sw(c, playing_flag);
    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
    c.g[A2][0] = Addr(gp.wrapping_sub(0x848)).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[A0][0] = 0xa;
    let stack_slot = c.g[V0][0] as u32;
    let pause_state = c.g[A0][0];
    Addr(stack_slot).sw(c, pause_state);
    c.g[V1][0] = 0x440000;
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x2918)).lw(c);
    c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x84).lw(c);
    let saved_flags = c.g[V0][0];
    Addr(gp.wrapping_sub(0x6a0)).sw(c, saved_flags);
    c.g[A0][0] = Addr(c.g[A0][0] as u32).off(0x64).lw(c);
    let stack_index = c.g[A1][0];
    Addr(gp.wrapping_sub(0x69c)).sw(c, stack_index);
    Addr(movie).off(0x14).sw(c, 0);
    c.g[V1][0] = Addr(c.g[A0][0] as u32).off(0x10).lw(c);
    let state_zero = c.g[V1][0] == 0;
    c.g[V0][0] = 2;
    if !state_zero {
        c.cycles += 2;
        if c.g[V1][0] != c.g[V0][0] {
            Addr(movie).off(0x14).sw(c, playing_flag);
        }
    }
    c.cycles += 22;
    call_ptr(c, 0x002e_a820, 0x0028_3a3c)?;
    c.g[A1][0] = Addr(gp.wrapping_sub(0x854)).lw(c);
    c.g[V1][0] = Addr(c.g[A1][0] as u32).off(0x10d8).lw(c);
    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x150).lh(c);
    c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x154).lw(c);
    let method = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, method, 0x0028_3a54)?;
    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
    c.g[A1][0] = 0;
    c.g[A2][0] = Addr(gp.wrapping_sub(0x854)).lw(c);
    let display_format = c.g[V1][0];
    Addr(movie).off(0x10).sw(c, display_format);
    c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x10d8).lw(c);
    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x140).lh(c);
    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x144).lw(c);
    let set_method = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, set_method, 0x0028_3a78)?;
    Callee {
        addr: 0x0028_b180,
        f: ee::s07::f_0028b180,
    }
    .call(c, 0x0028_3a80)?;
    c.g[A0][0] = c.g[V0][0];
    call_ptr(c, 0x0029_ce28, 0x0028_3a88)?;
    c.g[V0][0] = 1;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {

    // -------------------------------------------------------- command queue
}

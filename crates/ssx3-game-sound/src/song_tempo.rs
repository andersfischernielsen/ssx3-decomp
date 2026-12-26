//! `SongInstance_GetBeatMs` (0x2b2690), native: the length of a song's beat.
//!
//! PS2 float arithmetic in the compiled order. Left out on purpose: cycle charges and the scratch
//! registers (every caller reads `f0`).

use crate::abi::{arg, ret, set_fret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// The song record's tempo, in beats a minute.
const SONG_BPM: u32 = 0x90;
const SECONDS_A_MINUTE: i32 = 60;
const MS_A_SECOND: i32 = 1000;

/// The beat length in milliseconds at `bpm` beats a minute.
fn beat_ms(bpm: FpuF32) -> FpuF32 {
    FpuF32::from_i32(SECONDS_A_MINUTE).div(bpm) * FpuF32::from_i32(MS_A_SECOND)
}

/// `float SongInstance_GetBeatMs(SongInstance* instance)` (0x2b2690). An instance starts with the
/// address of its song record.
fn a_get_beat_ms(c: &mut Cpu) {
    let song = Addr(Addr(arg(c, 0)).read_u32(c));
    let ms = beat_ms(song.off(SONG_BPM).read_fpu(c));
    set_fret(c, ms);
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002b_2690, a_get_beat_ms, "SongInstance_GetBeatMs")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, fill};

    const MAGIC: u64 = 0x5e0a_4c05;
    const INSTANCE: u32 = DATA + 0x1_1004;
    const SONG: u32 = DATA + 0x1_1100;
    const RESULT: u32 = DATA + 0x1_1300;

    fn keep_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (result, pc) = (c.f[0], c.pc);
        c.bus.write32(RESULT, result);
        c.bus.write32(RESULT + 4, pc);
    }

    /// Ordinary tempos, zero (the division saturates) and edge bit patterns, with junk around
    /// both words.
    #[test]
    fn get_beat_ms_boundary() {
        fakes::boundary_mapped(
            |c| keep_result(c, ssx3_ee::s08::f_002b2690__generated),
            |c| keep_result(c, a_get_beat_ms),
            400,
            &|c, seed| {
                c.pc = 0x002b_2690;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                fill(c, &mut r, INSTANCE - 4, 4);
                fill(c, &mut r, SONG, 0x40);
                c.bus.write32(INSTANCE, SONG);
                let bpm = match seed % 4 {
                    0 => r.edge_f32(),
                    1 => 0,
                    _ => (60.0 + (r.next_u32() % 2000) as f32 / 10.0).to_bits(),
                };
                c.bus.write32(SONG + SONG_BPM, bpm);
                c.g[4][0] = (r.next_u32() as u64) << 32 | INSTANCE as u64;
            },
            kernel_map,
            &[],
        );
    }
}

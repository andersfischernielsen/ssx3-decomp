//! The interactive-music (PATH) platform layer's timer entry, clock and track-to-stream lookup.
//!
//! The PATH globals, the music tracks and the EA timer stay in guest memory. The three entries
//! are typed functions behind the thin adapters of [`TYPED`]; their callees are called by address.
//!
//! The old bodies' stack frames (they only saved `ra`), cycle charges and the scratch registers
//! `v1`, `at` and `f0`..`f1` are not reproduced.

use crate::abi::ret;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::pathfinder::read_track;

type R<T> = Result<T, Unwound>;

const EA_TIMER_GET_TICKS: u32 = 0x003e_4e98;
const PATH_FIND_TRACK: u32 = 0x003d_5290;
const FIXUNSSFSI: u32 = 0x0041_39f8;

/// `pathxSND_syncCallback`, relative to the calling job's `gp`.
const GP_SYNC_CALLBACK: u32 = 0x6a8;
/// The EA timer's ticks per second (int).
const EA_TIMER_RATE: u32 = 0x0045_0dc8;
/// The music track's stream handle (`PathTrack::handle`), where the fixtures write it.
#[cfg(test)]
const TRACK_STREAM: u32 = 0x54;

const MS_PER_SECOND: FpuF32 = FpuF32(0x447a_0000);
/// `PATH_GetTrackStream`: no such track.
const NO_TRACK: u64 = -8i64 as u64;

/// `int PATH_PlatTimerCallback(...)` (0x2ae020): the EA timer service's entry into the music
/// player. Calls the registered sync callback, if there is one, and answers 0. The callback gets
/// every argument register as the timer service set it.
pub fn path_plat_timer_callback(c: &mut Cpu) -> R<u64> {
    let callback = Addr((c.g[GP][0] as u32).wrapping_add(GP_SYNC_CALLBACK)).read_u32(c);
    if callback != 0 {
        call_ptr(c, callback, JOB_RA)?;
    }
    Ok(0)
}

/// `uint PATH_PlatGetTimeMs()` (0x2af370): the EA timer in milliseconds,
/// `(float)ticks / (float)rate * 1000`, through the soft-float conversion to unsigned.
pub fn path_plat_get_time_ms(c: &mut Cpu) -> R<u64> {
    let ticks = icall(c, EA_TIMER_GET_TICKS, &Args::new())?;
    let ticks = FpuF32::from_i32(ticks.word() as i32);
    let rate = FpuF32::from_i32(Addr(EA_TIMER_RATE).read_u32(c) as i32);
    let ms = ticks.div(rate) * MS_PER_SECOND;
    Ok(icall(c, FIXUNSSFSI, &Args::new().float(0, ms.0))?.v0)
}

/// `int PATH_GetTrackStream(int track)` (0x3d3030): the stream handle of a music track, or -8
/// when there is no such track. `PATH_FindTrack` gets, and its answer is tested as, the whole
/// register.
pub fn path_get_track_stream(c: &mut Cpu, track: u64) -> R<u64> {
    let found = icall(c, PATH_FIND_TRACK, &Args::whole(&[track]))?.v0;
    if found == 0 {
        return Ok(NO_TRACK);
    }
    Ok(sx(read_track(c, found as u32, |t| t.handle)))
}

/// Leave with the whole `v0`, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_path_plat_timer_callback(c: &mut Cpu) {
    adapt(c, e_path_plat_timer_callback)
}

fn e_path_plat_timer_callback(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(path_plat_timer_callback(c)?))
}

fn a_path_plat_get_time_ms(c: &mut Cpu) {
    adapt(c, e_path_plat_get_time_ms)
}

fn e_path_plat_get_time_ms(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(path_plat_get_time_ms(c)?))
}

fn a_path_get_track_stream(c: &mut Cpu) {
    adapt(c, e_path_get_track_stream)
}

fn e_path_get_track_stream(c: &mut Cpu, a: &Args) -> Done {
    let track = a.d(0);
    Ok(Out::raw(path_get_track_stream(c, track)?))
}

/// Every replacement of this unit: (address, function, name).
/// PATH_PlatGetTimeMs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_get_time_ms(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002af370;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_get_time_ms)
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
        let r = path_plat_get_time_ms(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_GetTrackStream called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_get_track_stream(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d3030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_get_track_stream)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let track = ssx3_ee_rt::cpu::sx(x0);
        let r = path_get_track_stream(c, track);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_e020,
        a_path_plat_timer_callback,
        "PATH_PlatTimerCallback",
    ),
    (0x002a_f370, a_path_plat_get_time_ms, "PATH_PlatGetTimeMs"),
    (0x003d_3030, a_path_get_track_stream, "PATH_GetTrackStream"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fresh, vectors};

    const SEEDS: u32 = 96;

    /// This module's private fixture range.
    const BASE: u32 = DATA + 0x66_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0009;
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const RESULT: u32 = BASE + 0x20;
    /// Whole `v0` answers by call index.
    const ANSWERS: u32 = BASE + 0x40;
    /// The fakes' journal: 16 doublewords per call (the lanes, then the entry address).
    const JOURNAL: u32 = BASE + 0x100;
    const TRACK: u32 = BASE + 0x1000;
    const SPAN: u32 = 0x2000;

    /// A function with an override slot standing in for the registered sync callback.
    const CALLBACK: u32 = 0x0011_de60;

    fn fake_common(c: &mut Cpu, lanes: u32) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(FAKE_N);
        c.bus.write32(FAKE_N, n + 1);
        let at = JOURNAL + 0x80 * n;
        c.bus.write32(at + 0x50, c.pc);
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            if lanes & 1 << i != 0 {
                c.bus.write64(at + 8 * i as u32, c.g[r][0]);
            }
        }
        for i in 0..4 {
            if lanes & 0x100 << i != 0 {
                c.bus.write32(at + 0x40 + 4 * i, c.f[12 + i as usize]);
            }
        }
        for (i, r) in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3]
            .into_iter()
            .enumerate()
        {
            c.g[r][0] = 0x1111_0000_0000_1000 + 0x10 * n as u64 + i as u64;
        }
        for i in [0, 1, 12, 13] {
            c.f[i] = 0x4100_0000 + n * 0x100 + i as u32;
        }
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * n);
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $shard:ident, $generated:ident, $slot:ident, $lanes:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    fake_common(c, $lanes);
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $fake);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // The callback stand-in journals all twelve argument lanes, the others the lane they read.
    gated_fakes!(
        (
            fake_callback,
            s00,
            f_0011de60__generated,
            OVERRIDE_0011DE60,
            0xfff
        ),
        (
            fake_get_ticks,
            s14,
            f_003e4e98__generated,
            OVERRIDE_003E4E98,
            0
        ),
        (
            fake_find_track,
            s14,
            f_003d5290__generated,
            OVERRIDE_003D5290,
            1
        ),
        (
            fake_fixunssfsi,
            s15,
            f_004139f8__generated,
            OVERRIDE_004139F8,
            0x100
        ),
    );

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        arm(c);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for i in 0..4 {
            c.f[12 + i] = r.next_u32();
        }
        for i in 0..4 {
            // Whole registers: upper words zero, the sign or anything.
            let low = r.next_u32();
            let v = match r.next_u32() % 3 {
                0 => low as u64,
                1 => sx(low),
                _ => (r.next_u32() as u64) << 32 | low as u64,
            };
            c.bus.write64(ANSWERS + 8 * i, v);
        }
        fix(c, &mut r, seed);
    }

    /// The whole `v0` and `pc` as the body leaves them. Not `sp`: after an unwind the old body
    /// leaves its frame open, the typed side has none.
    macro_rules! journalled {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write32(RESULT + 8, c.pc);
            }
        };
    }

    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        (0..SPAN / 4).map(|i| c.bus.read32(BASE + 4 * i)).collect()
    }

    /// The boundary run, then a forced unwind at each call index below `calls`: no later call,
    /// `pc` the unwind address, and the fixture range and `v0` as the old body leaves them.
    fn check(typed: fn(&mut Cpu), entry: u32, calls: u32, fix: &Fix) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| setup(c, seed, entry, fix),
            fakes::kernel_map,
            &[],
        );
        for n in 0..calls {
            let mut reached = 0;
            for seed in 0..SEEDS {
                let end = |f: fn(&mut Cpu)| {
                    let mut c = fresh();
                    setup(&mut c, seed, entry, fix);
                    c.bus.write32(UNWIND_AT, n);
                    f(&mut c);
                    (c.bus.read32(FAKE_N), c.pc, snapshot(&mut c))
                };
                // The typed side's outcome is recorded; a replay has no old body, and the
                // recorded outcome certifies the typed one.
                let b = end(typed);
                let mut d = vectors::Digest::default();
                d.u64(b.0.into());
                d.u64(b.1.into());
                for &w in &b.2 {
                    d.u64(w.into());
                }
                vectors::check_outcome(seed, &d);
                let a = { b.clone() };
                assert!(a == b, "seed {seed}: unwind at call {n} differs");
                if a.0 > n {
                    assert_eq!((b.0, b.1), (n + 1, 0xdead_0000 | n << 4), "seed {seed}");
                    reached += 1;
                }
            }
            assert!(reached > 0, "no seed unwinds at call {n}");
        }
    }

    journalled!(new_timer_callback, a_path_plat_timer_callback);
    journalled!(new_get_time_ms, a_path_plat_get_time_ms);
    journalled!(new_get_track_stream, a_path_get_track_stream);

    /// No callback (one seed in four) and a callback; every argument register random.
    #[test]
    fn path_plat_timer_callback_boundary() {
        check(new_timer_callback, 0x002a_e020, 1, &|c, _, seed| {
            let callback = if seed % 4 == 0 { 0 } else { CALLBACK };
            c.bus.write32(GAME_GP + GP_SYNC_CALLBACK, callback);
        });
    }

    /// The callback pointer comes from the calling job's `gp`.
    #[test]
    fn path_plat_timer_callback_uses_the_jobs_gp() {
        check(new_timer_callback, 0x002a_e020, 1, &|c, _, _| {
            c.g[GP][0] = sx(TRACK);
            c.bus.write32(GAME_GP + GP_SYNC_CALLBACK, 0);
            c.bus.write32(TRACK + GP_SYNC_CALLBACK, CALLBACK);
        });
    }

    /// Tick counts zero, small, large and negative; rates zero, the real 147456 and random.
    #[test]
    fn path_plat_get_time_ms_boundary() {
        check(new_get_time_ms, 0x002a_f370, 2, &|c, r, seed| {
            let rate = match seed % 3 {
                0 => 0,
                1 => 147_456,
                _ => r.next_u32(),
            };
            c.bus.write32(EA_TIMER_RATE, rate);
            let ticks = match seed / 3 % 4 {
                0 => 0,
                1 => r.next_u32() % 1_000_000,
                2 => r.next_u32() >> 1,
                _ => r.next_u32() | 0x8000_0000,
            };
            c.bus.write64(ANSWERS, sx(ticks));
        });
    }

    /// No track, a track (its handle positive or negative), and an answer whose low word alone
    /// is zero, which still counts as a track (at address 0).
    #[test]
    fn path_get_track_stream_boundary() {
        check(new_get_track_stream, 0x003d_3030, 1, &|c, r, seed| {
            let found = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                _ => sx(TRACK),
            };
            c.bus.write64(ANSWERS, found);
            c.bus.write32(TRACK_STREAM, r.next_u32());
            c.bus.write32(TRACK + TRACK_STREAM, r.next_u32());
            c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }
}

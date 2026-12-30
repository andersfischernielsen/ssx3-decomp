//! `BankMonitor_FindInstance` (0x2ad550) and `BankMonitor_StopHandle` (0x2ad5f0) of
//! `cBankMonitor`, native: the search of the bank monitor's 64 instances by kind and id, and the
//! reset or fade-out of the instance found.
//!
//! The bank monitor stays in guest RAM, read through the typed audio views
//! (`read_audio_base`, `BankMonitorInstance`); `BankInstance_PollFree`, `BankInstance_Reset` and
//! `BankInstance_FadeVolume` are called by address, with `fade` in `f12` where the old body set it.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and saved registers, and the registers
//! the old bodies left behind.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MONITOR, read_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// Callees that stay register-level (called by address).
const BANK_POLL_FREE: u32 = 0x002a_bb80;

/// The bank monitor's array of 64 instances of 0xc0 bytes (`bank_monitor_instance`).
const INSTANCE_SIZE: u32 = 0xc0;
const INSTANCE_COUNT: u32 = 64;
const SIGNED_MINUS_ONE: u32 = 0xffff_ffff;

/// A call whose whole 64-bit `v0` the caller tests.
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// `BankInstance* BankMonitor_FindInstance(BankMonitor*, id, kind)` (0x2ad550): the first of the
/// 64 instances that `BankInstance_PollFree` reports 0 for and whose kind and id words are the
/// 64-bit `kind` and `id`; 0 if none. The audit's `a3` is stale.
pub fn bank_monitor_find_instance(c: &mut Cpu, bm: u32, id: u64, kind: u64) -> R<u32> {
    let mut off = 0u32;
    for _ in 0..INSTANCE_COUNT {
        let base = read_audio_base(c, bm, BANK_MONITOR, |a| a.bank_monitor_instance);
        let polled = gcall64(c, BANK_POLL_FREE, [base.wrapping_add(off)])?;
        if polled == 0 {
            let base = read_audio_base(c, bm, BANK_MONITOR, |a| a.bank_monitor_instance);
            let p = base.wrapping_add(off);
            let (inst_kind, inst_handle) = c
                .read_object::<crate::sound_state::BankMonitorInstance, _>(p, |i| {
                    (i.kind, i.handle)
                });
            if sx(inst_kind) == kind && sx(inst_handle) == id {
                return Ok(p);
            }
        }
        off = off.wrapping_add(INSTANCE_SIZE);
    }
    Ok(0)
}

/// `void BankMonitor_StopHandle(BankMonitor*, id, kind, float fade)` (0x2ad5f0): the found
/// instance is reset (`fade == 0`) or faded out. `fade` is in `f12`, which the search calls see
/// too and may change, so it is loaded again for the fade. The audit's `a3` is stale.
pub fn bank_monitor_stop_handle(c: &mut Cpu, bm: u32, id: u64, kind: u64, fade: FpuF32) -> R<()> {
    c.f[12] = fade.0;
    let instance = bank_monitor_find_instance(c, bm, id, kind)?;
    if instance == 0 {
        return Ok(());
    }
    if fade.eq_s(FpuF32::ZERO) {
        crate::streamsys::call_bank_monitor_instance_reset(c, instance)?;
    } else {
        crate::streamsys_2::call_bank_monitor_instance_fade_volume(
            c,
            instance,
            SIGNED_MINUS_ONE,
            1,
            fade.0,
        )?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound). `v0` is whatever the last callee left.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], with an integer result.
fn done_v(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bank_monitor_find_instance(c: &mut Cpu) {
    adapt(c, e_bank_monitor_find_instance)
}

fn e_bank_monitor_find_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_find_instance(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bank_monitor_stop_handle(c: &mut Cpu) {
    adapt(c, e_bank_monitor_stop_handle)
}

fn e_bank_monitor_stop_handle(c: &mut Cpu, a: &Args) -> Done {
    let fade = a.f(0);
    bank_monitor_stop_handle(c, a.w(0), a.d(1), a.d(2), fade)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BankMonitor_FindInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_find_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_find_instance)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bank_monitor_find_instance(c, x0, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_StopHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_stop_handle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad5f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_stop_handle)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let fade = ssx3_game_base::ps2f::FpuF32(f0);
        let r = bank_monitor_stop_handle(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            fade,
        );
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_d550,
        a_bank_monitor_find_instance,
        "BankMonitor_FindInstance",
    ),
    (
        0x002a_d5f0,
        a_bank_monitor_stop_handle,
        "BankMonitor_StopHandle",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x7f0;
    const MAGIC: u32 = 0x4e38_4301;
    const SALT: u64 = 0x4e38_4301;

    /// The bank monitor's instance array pointer (the fixture writes it raw).
    const BM_INSTANCES: u32 = 0x8ec;

    // The fixtures live in `DATA + 0x10000..0x20000`.
    const W: u32 = DATA + 0x1_0000;
    /// The number of method-table fakes called so far.
    const VN: u32 = W;
    /// What the method-table fakes answer (by call index modulo 16) and the `f14` they saw.
    const VSCRIPT: u32 = W + 0x10;
    const F14LOG: u32 = W + 0x50;
    /// `TrackSound`'s `t0` / `t1`, `KillRiderTimers`' rider, the recorded curve buffers.
    const REC_T0: u32 = W + 0x90;
    const REC_T1: u32 = W + 0x94;
    const REC_RIDER: u32 = W + 0x98;
    const REC_N: u32 = W + 0xa0;
    const REC: u32 = W + 0x100;
    /// What `BankInstance_PollFree` answers per instance.
    const POLLS: u32 = W + 0x200;
    /// The answers of the fakes (one word each).
    const ANS: u32 = W + 0x400;
    const RES: u32 = W + 0x600;
    const INST: u32 = W + 0x5000;
    const BM: u32 = W + 0xa400;

    // The cells of `ANS`.
    const A_BE_GET: u32 = 0;
    const A_FIND_RIDER: u32 = 1;
    const A_GAIN: u32 = 2;
    const A_LISTENER: u32 = 3;
    const A_REPLAYING: u32 = 4;
    const A_FIND_VIEW: u32 = 5;
    const A_ANY_VIEW: u32 = 6;
    const A_MUSIC: u32 = 7;
    const A_SOUND2: u32 = 8;
    const A_PUSHED: u32 = 9;
    const A_TRACKED: u32 = 10;
    const A_RAND: u32 = 11;
    const A_CURVE5: u32 = 12;
    const A_CURVE_TABLE: u32 = 13;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn ans(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS + 4 * i)
    }

    /// `EvalCurve5` records the ten words it is given.
    fn record_curve(c: &mut Cpu) {
        let buf = c.g[A0][0] as u32;
        let n = c.bus.read32(REC_N);
        for i in 0..10 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(REC + 0x40 * n + 4 * i, w);
        }
        c.bus.write32(REC_N, n + 1);
    }

    /// The real call may destroy `f12`.
    fn poll(c: &mut Cpu) -> u32 {
        c.f[12] = 0x7f7f_dead;
        let n = ((c.g[A0][0] as u32).wrapping_sub(INST) / INSTANCE_SIZE) & 63;
        c.bus.read32(POLLS + 4 * n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| ans(c, A_BE_GET);
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |_| 0;
        fake_find_rider s07 OVERRIDE_00270730 f_00270730__generated |c| ans(c, A_FIND_RIDER);
        fake_cancel_highlight s07 OVERRIDE_00270DE0 f_00270de0__generated |_| 0;
        fake_cancel_instant s07 OVERRIDE_00270628 f_00270628__generated |_| 0;
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| ans(c, A_GAIN);
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| ans(c, A_LISTENER);
        fake_replaying s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| ans(c, A_REPLAYING);
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| ans(c, A_FIND_VIEW);
        fake_any_view s07 OVERRIDE_00288C08 f_00288c08__generated |c| ans(c, A_ANY_VIEW);
        fake_music s07 OVERRIDE_0028D960 f_0028d960__generated |c| ans(c, A_MUSIC);
        fake_music_trigger s07 OVERRIDE_0028D988 f_0028d988__generated |_| 0;
        fake_sound2 s07 OVERRIDE_002899E8 f_002899e8__generated |c| ans(c, A_SOUND2);
        fake_music_paint s07 OVERRIDE_002899F8 f_002899f8__generated |_| 0;
        fake_mix_paint s07 OVERRIDE_00289C98 f_00289c98__generated |_| 0;
        fake_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| ans(c, A_PUSHED);
        fake_curve5 s07 OVERRIDE_00290B58 f_00290b58__generated |c| {
            record_curve(c);
            c.f[0] = ans(c, A_CURVE5);
            0
        };
        fake_curve_table s07 OVERRIDE_00290C10 f_00290c10__generated |c| {
            c.f[0] = ans(c, A_CURVE_TABLE);
            0
        };
        fake_kill_timers s07 OVERRIDE_00292AE8 f_00292ae8__generated |c| {
            // The harness takes a 0 in `a1` for an argument that is not passed.
            let rider = c.g[A1][0] as u32;
            c.bus.write32(REC_RIDER, rider);
            0
        };
        fake_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| ans(c, A_TRACKED);
        fake_track_sound s08 OVERRIDE_00295628 f_00295628__generated |c| {
            let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
            c.bus.write32(REC_T0, t0);
            c.bus.write32(REC_T1, t1);
            0
        };
        fake_radius s08 OVERRIDE_002A9988 f_002a9988__generated |_| 0;
        fake_reset s08 OVERRIDE_002ABB38 f_002abb38__generated |_| 0;
        fake_poll s08 OVERRIDE_002ABB80 f_002abb80__generated poll;
        fake_fade s08 OVERRIDE_002ACB80 f_002acb80__generated |_| 0;
        fake_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| ans(c, A_RAND);
    }

    /// The method-table calls (targets `FAKE + off`) answer the next word of `VSCRIPT` and log
    /// the `f14` they saw; the rest maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x100).contains(&t) {
            let n = c.bus.read32(VN);
            c.bus.write32(VN, n + 1);
            let v = c.bus.read32(VSCRIPT + 4 * (n & 15));
            let f14 = c.f[14];
            c.bus.write32(F14LOG + 4 * (n & 15), f14);
            return Map::AsWith(*r, sx(v));
        }
        fakes::kernel_map(c, r)
    }

    /// As [`vmap`]; the old stop and search bodies are reached through traced calls that the
    /// typed chain makes natively.
    fn smap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x002a_d550 | 0x002a_d5f0 => Map::Drop(0),
            _ => vmap(c, r),
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// A machine for the function at `entry`: scrambled registers, `pc` at the entry (the old
    /// bodies written as loops start from it), the fakes armed.
    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        r
    }

    /// The bank monitor's 64 instances (kind and id words from small sets) and what
    /// `PollFree` answers for each.
    fn instances(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, INST, 64 * 0x30);
        for i in 0..64 {
            let kind = pick(r, &[1, 1, 2, 3]);
            let id = pick(r, &[5, 5, 6, 0x8000_0001]);
            put32(c, INST + INSTANCE_SIZE * i, kind);
            put32(c, INST + INSTANCE_SIZE * i + 4, id);
            let p = pick(r, &[0, 0, 0, 1, u32::MAX]);
            put32(c, POLLS + 4 * i, p);
        }
    }

    /// 64 instances with kinds and ids from small sets: a match at some index, none (0), a
    /// poll answer that rejects an instance, a 64-bit id without sign extension.
    #[test]
    fn bank_monitor_find_instance_boundary() {
        store_v0!(t, a_bank_monitor_find_instance);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x002a_d550);
                instances(c, &mut r);
                put32(c, BM + BM_INSTANCES, INST);
                let id = pick(&mut r, &[5, 6, 0x8000_0001, 9]);
                let kind = pick(&mut r, &[1, 2, 3, 4]);
                args(c, &[BM, id, kind]);
                if seed % 5 == 0 {
                    c.g[A1][0] = 0x1_0000_0000 | id as u64;
                }
            },
            vmap,
            &[],
        );
    }

    /// The same instances; the fade `0.0`, `-0.0` (reset), `0.5`, a denormal and `-2.0` (fade
    /// out) in `f12`, which the search's poll calls see.
    #[test]
    fn bank_monitor_stop_handle_boundary() {
        fakes::boundary_mapped(
            a_bank_monitor_stop_handle,
            SEEDS,
            &|c, seed| {
                let mut r = start(c, seed, 0x002a_d5f0);
                instances(c, &mut r);
                put32(c, BM + BM_INSTANCES, INST);
                let id = pick(&mut r, &[5, 6, 0x8000_0001, 9]);
                let kind = pick(&mut r, &[1, 2, 3, 4]);
                args(c, &[BM, id, kind]);
                c.f[12] = pickf(&mut r, &[0.0, -0.0, 0.5, 1e-40, -2.0]);
            },
            smap,
            &[],
        );
    }
}

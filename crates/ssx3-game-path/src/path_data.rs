//! `PathData_SetBuffer`, `Path_GetLength` and `Path_GetFirstEventType1Start` (`cPathData`,
//! `cPath`), native: the path data buffer, the length of a path and the start of its first type-1
//! event. Their old bodies were register-level (`bx/bxstringctor.rs`); the generated twins are the
//! oracle of the tests.
//!
//! The path tables stay in guest RAM where register-level code still reads them, through named
//! offsets. The call into `PathData_Parse` goes through its direct-call wrapper.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the argument
//! registers the old bodies left stale, the `f1` that `Path_GetLength` leaves beside its result,
//! the `AT` / `f0` scratch of the leaf bodies and the `LO` / `HI` of the index multiplies.

use crate::abi::{ret, set_fret, set_ret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::read_path;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `int PathData_SetBuffer(PathData* this, void* blob)` (0x26ad70): remember the path blob
/// (`+0x48`), mark it loaded (`+0x4c`), re-parse it; always answers 1.
pub fn path_data_set_buffer(c: &mut Cpu, this: u32, blob: u32) -> R<u32> {
    wr32(c, this.wrapping_add(0x48), blob);
    wr32(c, this.wrapping_add(0x4c), 1);
    ssx3_game_bx::bxstringctor_3::call_path_data_parse(c, this)?;
    Ok(1)
}

/// `float Path_GetLength(Path* path)` (0x26ac48): the sum of the segment lengths (the float at
/// `+0xc` of the 0x10-byte segments at `path->segments` (`+0x18`); the count is the signed word
/// at `+8`), added in order with the FPU's `add.s`.
pub fn path_get_length(c: &mut Cpu, path: u32) -> FpuF32 {
    let (count, segments) = read_path(c, path, |p| (p.num_nodes, p.nodes));
    let mut sum = FpuF32::ZERO;
    if count > 0 {
        for i in 0..count as u32 {
            let at = segments
                .wrapping_add(0xc)
                .wrapping_add(i.wrapping_mul(0x10));
            sum = sum + FpuF32(rd32(c, at));
        }
    }
    sum
}

/// `float Path_GetFirstEventType1Start(tPathTable* t)` (0x26a138): the `ParamStart` (`+8`) of
/// the first of the `{int count; Event* events;}` table's 0x10-byte events whose type (`+0`) is 1,
/// or -1.0.
pub fn path_first_event_type1_start(c: &mut Cpu, table: u32) -> FpuF32 {
    let count = rd32(c, table) as i32;
    if count > 0 {
        let events = rd32(c, table.wrapping_add(4));
        for i in 0..count as u32 {
            let event = events.wrapping_add(i.wrapping_mul(0x10));
            if rd32(c, event) == 1 {
                return FpuF32(rd32(c, event.wrapping_add(8)));
            }
        }
    }
    FpuF32(0xbf80_0000)
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls and answers a word in `v0`: set it and put the caller's
/// return address back (nothing if a callee unwound).
fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_set_buffer(c: &mut Cpu) {
    adapt(c, e_path_set_buffer)
}

fn e_path_set_buffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_set_buffer(c, a.w(0), a.w(1))?))
}

fn a_path_get_length(c: &mut Cpu) {
    adapt(c, e_path_get_length)
}

fn e_path_get_length(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(path_get_length(c, a.w(0))))
}

fn a_path_first_event(c: &mut Cpu) {
    adapt(c, e_path_first_event)
}

fn e_path_first_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(path_first_event_type1_start(c, a.w(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// Path_GetFirstEventType1Start called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_first_event(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026a138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_first_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let start = path_first_event_type1_start(c, x0);
        set_fret(c, start);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Path_GetLength called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_get_length(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ac48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_get_length)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let len = path_get_length(c, x0);
        set_fret(c, len);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_SetBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_set_buffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ad70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_set_buffer)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_data_set_buffer(c, x0, x1);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_ad70, a_path_set_buffer, "PathData_SetBuffer"),
    (0x0026_ac48, a_path_get_length, "Path_GetLength"),
    (
        0x0026_a138,
        a_path_first_event,
        "Path_GetFirstEventType1Start",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrappers store `v0` and `f0`.
    const RES: u32 = DATA + 0x7_0000;

    /// Fixture areas (all within `DATA + 0x7_0000..0x8_0000`).
    const OBJ: u32 = DATA + 0x7_1000;
    const AUX: u32 = DATA + 0x7_1800;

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

    /// The real bodies of the register-level callees that are too heavy or too far from these
    /// functions run while the gate is off; with it on they answer 0 (the fill also does its
    /// work, so the RAM comparison sees how much of the block the reset clears).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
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
        fake_path_parse s07 OVERRIDE_0026ADF0 f_0026adf0__generated;
        fake_seq_clear s10 OVERRIDE_00314668 f_00314668__generated;
        fake_seq_fade_out_all s10 OVERRIDE_003146D0 f_003146d0__generated;
        fake_seq_remove_trigger s10 OVERRIDE_00314718 f_00314718__generated;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4503 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Finite float values (the PS2 float has no NaN or infinity); the last ones are large
    /// enough to saturate sums.
    const POOL: [f32; 12] = [
        0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0, 3.0e38, -3.0e38,
    ];

    /// Store `v0` (all 64 bits) and `f0` where the RAM comparison sees them.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let f = c.f[0];
                c.bus.write32(RES + 8, f);
            }
        };
    }

    /// The blob and the loaded flag land in the object, the parse is called with the object, the
    /// answer is 1 (stored).
    #[test]
    fn path_data_set_buffer_boundary() {
        store_v0!(t, a_path_set_buffer);
        run(t, 0x0026_ad70, &|c, r, _| {
            fill(c, r, OBJ, 0x30);
            let blob = r.next_u32();
            args(c, &[OBJ, blob]);
        });
    }

    /// Segment counts zero, one, three, seven, negative and twelve; lengths of edge values
    /// (saturating sums, negative lengths); `f0` is compared.
    #[test]
    fn path_get_length_boundary() {
        store_f0!(t, a_path_get_length);
        run(t, 0x0026_ac48, &|c, r, seed| {
            fill(c, r, OBJ, 0x20);
            let n = pick(r, &[0, 1, 3, 7, 0xffff_fffe, 12]);
            put32(c, OBJ + 8, n);
            put32(c, OBJ + 0x18, AUX);
            for i in 0..12 {
                fill(c, r, AUX + 0x10 * i, 4);
                let len = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    pickf(r, &POOL)
                };
                put32(c, AUX + 0x10 * i + 0xc, len);
            }
            args(c, &[OBJ]);
        });
    }

    /// Counts zero, negative and positive; the first type-1 event first, later or missing (a
    /// third of the seeds have none); `f0` is compared.
    #[test]
    fn path_first_event_type1_start_boundary() {
        store_f0!(t, a_path_first_event);
        run(t, 0x0026_a138, &|c, r, seed| {
            fill(c, r, OBJ, 0x10);
            let n = pick(r, &[0, 0xffff_ffff, 1, 2, 5, 9]);
            put32(c, OBJ, n);
            put32(c, OBJ + 4, AUX);
            let types: &[u32] = if seed % 3 == 0 {
                &[0, 2, 3, 0x8000]
            } else {
                &[0, 1, 2, 3, 1]
            };
            for i in 0..9 {
                fill(c, r, AUX + 0x10 * i, 4);
                let t = pick(r, types);
                put32(c, AUX + 0x10 * i, t);
                let start = pickf(r, &POOL);
                put32(c, AUX + 0x10 * i + 8, start);
            }
            args(c, &[OBJ]);
        });
    }
}

//! The VU0 helpers of the intersection cache builder (`AIFwdDiffCache_BuildEntry`, 0x327c00),
//! native (`docs/plans/single-loop.md`, cluster n10, list `list-n10-vu-cache`):
//! `Vu0_LoadRegsAndCall` (0x391418), `Vu0_CopyOutputMem` (0x391480) and `Vu0_ReadVI1`
//! (0x3914f8).
//!
//! The microprogram `Vu0_LoadRegsAndCall` starts (VU0 address 0: 3904 bytes uploaded by
//! `Vu0_UploadMicrocodeA` as two MPG commands from 0x43bd38 and 0x43c540; the hand port is
//! `vu0lib::matrix_chain`) is a bicubic patch evaluation on a 10 x 10 grid, not a forward
//! difference. The 16 coefficient quads are four column sets of four; pass `k` combines each
//! set with `BASIS[k]` (`[t^3, t^2, t, 1]`, `t = k / 9`) into one vector per set, and vector
//! `j` of the pass is those four combined with `BASIS[j]`. The basis is the constant table
//! `Vu0_UploadMicrocodeB` unpacks into VU0 data quads 16..25 (stream at 0x43ccb8); nothing else
//! writes there, so it is a constant here ([`patch_grid`], in the microprogram's `MUL`/`MADD`
//! order with the VU's truncating arithmetic). The 100 result quads (`w` = 1.0, the table's
//! `w`) go to VU0 data quad 32 (0x11004200), where `Vu0_CopyOutputMem` copies them out and the
//! visibility routines of the same microprogram (entries 0xdb8, 0xe80, 0xef0) read them.
//!
//! The basis constant has exactly one producer. `Vu0_UploadMicrocodeB` (0x391360, called once,
//! from `Renderer_Init` at 0x375a94, right after `Vu0_UploadMicrocodeA` at 0x375a8c) kicks the
//! DMA chain at 0x43cca0 into VIF0: `STCYCL 4/4`, `UNPACK V4-32` to data quad 16, 10 quads.
//! Nothing else reaches VU0 data memory: the only other VIF0 chain (A's, 0x43bd00) is two MPG
//! commands (code at 0 and 0x800, 3904 bytes); the only EE code that touches VIF0/D0 is the
//! two uploads and the SDK's `sceDevVif0*` register helpers (no data transfer); no EE code
//! forms an address in 0x11004000..0x11008000 except `Vu0_CopyOutputMem` itself (reads); the
//! unreferenced DMA sender at 0x371a58 (no call, jump or pointer reaches it) is dead; and the
//! microprogram stores only through `SQI` in entry 0x000, from quad 32 (the hand port
//! `vu0lib` has no other store and is tested against the translated microcode, memory
//! included). `BASIS` is the stream the boot code unpacks (checked against the executable while
//! the test image was the executable's, before #339).
//!
//! `Vu0_LoadRegsAndCall` reads its 16 quads before it writes (its source may alias the window)
//! and publishes the grid in VU0 data memory, the one place register-level readers still look.
//! `Vu0_CopyOutputMem` copies quad by quad, read then write, so a destination that overlaps the
//! window (or its mirrors) propagates forward as before. It is `void`: the old body leaves
//! `v0`/`v1` as the last quads it loaded, which the one caller does not read.
//!
//! `Vu0_ReadVI1` stays a hardware bridge, not a native state: it is one VU0 control register
//! read (`c.bus.plat.read_ctrl(1)`). VI1 is not a result of the chain (entry 0x000 never
//! writes it), so the value is whatever the last culling pass or matrix upload left; it is
//! returned because the function's contract is to return it, and the one caller (0x327c38) discards it.
//!
//! Not reproduced on purpose: cycle charges and the event check of the copy loop, and the VU0
//! leftover state the microprogram's run leaves behind (VF1..16 loaded from the coefficients,
//! VF17..28, the accumulator, VI3/4/5/7, the flags, CMSAR0, the program counter).
//!
//! Why that state is dead for the `Vu0_LoadRegsAndCall` entry. Every EE site that runs the
//! microprogram (`vcallms`/`vcallmsr`: 0x122278, 0x229fc8, 0x22a128, 0x22a270, 0x22a5a0,
//! 0x22a698, 0x22a770, 0x22a830, 0x2d2058, 0x32b6a8, 0x37de88, 0x391418, 0x3fe818) reaches only
//! the entries 0x000 (this function), 0x570, 0x6e0, 0x828, 0xdb8 and 0xef0, and each loads
//! its own operands first: Nash_Classify* VF20..22 and VI14 (VI1 is peeked before the call,
//! so VI1/VI2, which entry 0x000 never writes, must agree: tested), Nash_Collect* VF22 and
//! VI14, Nash_CullNode VF1..3, `itof`, VF10..13, `mula`/`madd` (xyz only, so VF15/16.w and
//! ACC.w are leftovers; the box routine reads lo/hi only through x/y/z broadcasts and writes
//! its corners in full), then for its plane test VF1..6 and VI27; ClipTestBox VF15/16, VF10..13
//! and VI27; World_IsOccluded VF1..6 and VI27. The typed 0x32b6a8/0x122278 do not use the
//! machine; 0x3fe818's only caller is dead. The other COP2 code of the game saves and restores
//! VF/ACC/flags as a round trip (`VU0_Save/RestoreContext`, `SND_Save/RestoreVu0Context`,
//! the flag helpers) or copies whole registers only to ignore the lanes no one wrote
//! (0x30ecd8, 0x30f2b0, 0x32b6e0: padding lanes and the upper halves of GPRs). That is
//! a static argument; `tests::a_native_build_leaves_nothing_the_consumers_read` checks it on
//! two machines that start in the same random VU0 state (VI1..15 and the flags included, so
//! it also shows that entry 0x000 does not depend on them), one running the old build (the
//! real microprogram, on the interpreter and on the hand port) and one the native build, with
//! the consumer sequences above run on both.

use crate::abi::{arg, ret, set_ret};
use crate::guest::Addr;
use crate::ps2f::{Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// Samples per axis of the grid.
pub const GRID: usize = 10;
/// Quads of one grid (`GRID` x `GRID`).
pub const GRID_QUADS: usize = GRID * GRID;
/// Coefficient quads of one patch (four column sets of four).
pub const PATCH_QUADS: usize = 16;
/// VU0 data quad 32 (`0x11004000 + 0x200`): where the microprogram stores the grid.
pub const VU0_OUTPUT_MEM: u32 = 0x1100_4200;

const fn quad(x: u32, y: u32, z: u32, w: u32) -> Vec4 {
    Vec4 {
        x: VuF32(x),
        y: VuF32(y),
        z: VuF32(z),
        w: VuF32(w),
    }
}

/// `[t^3, t^2, t, 1]` for `t = k / 9`, as the boot table holds it (ELF 0x43ccb8).
const BASIS: [Vec4; GRID] = [
    quad(0x0000_0000, 0x0000_0000, 0x0000_0000, 0x3f80_0000),
    quad(0x3ab3_cc07, 0x3c4a_4588, 0x3de3_8e39, 0x3f80_0000),
    quad(0x3c33_cc07, 0x3d4a_4588, 0x3e63_8e39, 0x3f80_0000),
    quad(0x3d17_b426, 0x3de3_8e39, 0x3eaa_aaaa, 0x3f80_0000),
    quad(0x3db3_cc07, 0x3e4a_4588, 0x3ee3_8e39, 0x3f80_0000),
    quad(0x3e2f_953f, 0x3e9e_0652, 0x3f0e_38e3, 0x3f80_0000),
    quad(0x3e97_b426, 0x3ee3_8e39, 0x3f2a_aaaa, 0x3f80_0000),
    quad(0x3ef0_e65d, 0x3f1a_dd3c, 0x3f47_1c71, 0x3f80_0000),
    quad(0x3f33_cc07, 0x3f4a_4588, 0x3f63_8e39, 0x3f80_0000),
    quad(0x3f80_0000, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000),
];

/// One output lane: `a0 * w.x`, then `MADD` with `a1 * w.y`, `a2 * w.z`, `a3 * w.w`, each
/// product and each sum truncated as the VU does.
fn mad4(a: [VuF32; 4], w: Vec4) -> VuF32 {
    let acc = a[0] * w.x;
    let acc = VuF32::madd(acc, a[1], w.y);
    let acc = VuF32::madd(acc, a[2], w.z);
    VuF32::madd(acc, a[3], w.w)
}

/// The 100 quads the microprogram stores (`10 * k + j`: pass `k`, vector `j`) for the 16
/// coefficient quads (their `w` lanes are not read).
pub fn patch_grid(coeffs: &[Vec4; PATCH_QUADS]) -> [Vec4; GRID_QUADS] {
    let rows = coeffs.map(|v| [v.x, v.y, v.z]);
    let mut out = [Vec4::default(); GRID_QUADS];
    for (k, b) in BASIS.iter().enumerate() {
        let mut sets = [[VuF32::ZERO; 3]; 4];
        for (s, set) in sets.iter_mut().enumerate() {
            for (lane, v) in set.iter_mut().enumerate() {
                let col = |i: usize| rows[4 * s + i][lane];
                *v = mad4([col(0), col(1), col(2), col(3)], *b);
            }
        }
        for (j, s) in BASIS.iter().enumerate() {
            let at = |lane: usize| {
                let col = |i: usize| sets[i][lane];
                mad4([col(0), col(1), col(2), col(3)], *s)
            };
            out[GRID * k + j] = Vec4 {
                x: at(0),
                y: at(1),
                z: at(2),
                w: BASIS[0].w,
            };
        }
    }
    out
}

/// `Vu0_LoadRegsAndCall(_, coeffs)`: the grid of the 16 coefficient quads at `coeffs`, stored
/// at [`VU0_OUTPUT_MEM`].
pub fn vu0_load_regs_and_call(c: &mut Cpu, coeffs: Addr) {
    let mut q = [Vec4::default(); PATCH_QUADS];
    for (i, v) in q.iter_mut().enumerate() {
        *v = coeffs.off(16 * i as u32).read_vec4(c);
    }
    for (i, v) in patch_grid(&q).iter().enumerate() {
        Addr(VU0_OUTPUT_MEM + 16 * i as u32).write_vec4(c, *v);
    }
}

/// `Vu0_CopyOutputMem(_, dst)`: the 100 quads at [`VU0_OUTPUT_MEM`] to `dst`, in order, one
/// read and one write per quad.
pub fn vu0_copy_output_mem(c: &mut Cpu, dst: Addr) {
    for i in 0..GRID_QUADS as u32 {
        let q = Addr(VU0_OUTPUT_MEM + 16 * i).read_vec4(c);
        dst.off(16 * i).write_vec4(c, q);
    }
}

/// `Vu0_CopyOutputMem` by value: the 100 quads at [`VU0_OUTPUT_MEM`], in order. A typed caller
/// that owns the destination (the cache entry's vertex grid) writes them itself, with no guest
/// pointer lent to [`vu0_copy_output_mem`].
pub fn vu0_copy_output_value(c: &mut Cpu) -> [Vec4; GRID_QUADS] {
    std::array::from_fn(|i| Addr(VU0_OUTPUT_MEM + 16 * i as u32).read_vec4(c))
}

/// `Vu0_ReadVI1()`: VU0's integer register 1 (a 16-bit value, zero-extended).
pub fn vu0_read_vi1(c: &mut Cpu) -> u32 {
    c.bus.plat.read_ctrl(1)
}

fn a_vu0_load_regs_and_call(c: &mut Cpu) {
    vu0_load_regs_and_call(c, Addr(arg(c, 1)));
    set_ret(c, 0);
    ret(c);
}

fn a_vu0_copy_output_mem(c: &mut Cpu) {
    adapt(c, e_vu0_copy_output_mem)
}

fn e_vu0_copy_output_mem(c: &mut Cpu, a: &Args) -> Done {
    vu0_copy_output_mem(c, Addr(a.w(1)));
    Ok(Out::VOID)
}

fn a_vu0_read_vi1(c: &mut Cpu) {
    adapt(c, e_vu0_read_vi1)
}

fn e_vu0_read_vi1(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(vu0_read_vi1(c)))
}

/// The replacements of this unit: (address, adapter, name).
/// Vu0_LoadRegsAndCall called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vu0_load_regs_and_call(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00391418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vu0_load_regs_and_call)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        vu0_load_regs_and_call(c, Addr(x1));
        set_ret(c, 0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Vu0_ReadVI1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vu0_read_vi1(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003914f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vu0_read_vi1)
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
        let v = vu0_read_vi1(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_1418, a_vu0_load_regs_and_call, "Vu0_LoadRegsAndCall"),
    (0x0039_1480, a_vu0_copy_output_mem, "Vu0_CopyOutputMem"),
    (0x0039_14f8, a_vu0_read_vi1, "Vu0_ReadVI1"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, elf_image, fresh, put_vec, scramble};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::vu0::{Src, W};
    use ssx3_ps2::platform::machine_of;
    use ssx3_ps2::vu::vu0lib;

    /// VU0 data memory, and its quads 16..25 where the boot upload leaves the basis.
    const VU0_DATA: u32 = 0x1100_4000;
    const VU0_TABLE: u32 = 0x1100_4100;
    /// The coefficients of a run of the real microprogram are staged here.
    const COEFFS: u32 = DATA + 0x10000;

    fn quad_at(c: &mut Cpu, at: u32) -> [u32; 4] {
        let q = c.bus.read128(at);
        [
            q as u32,
            (q >> 32) as u32,
            (q >> 64) as u32,
            (q >> 96) as u32,
        ]
    }

    fn vec4(q: [u32; 4]) -> Vec4 {
        quad(q[0], q[1], q[2], q[3])
    }

    fn bits(v: Vec4) -> [u32; 4] {
        [v.x.0, v.y.0, v.z.0, v.w.0]
    }

    /// The game's VU0 state after boot, as far as the builder needs it: the basis in data memory
    /// (quads 16..25, as the boot upload leaves them: [`BASIS`]) and the microprogram. The
    /// synthetic image holds no microcode to upload, so the microprogram runs as its hand port
    /// (`vu0lib`, tested against the translated microcode in `ssx3-vu`), the executor of every
    /// pc with no upload segment, as the other VU0 fixtures run it.
    fn install(c: &mut Cpu) {
        for (k, b) in BASIS.iter().enumerate() {
            put_vec(c, VU0_TABLE + 16 * k as u32, bits(*b));
        }
        let vu = &mut machine_of(&mut c.bus.plat).hw.vu0;
        vu.fallback = Some(vu0lib::run);
        assert_eq!(
            vu.segment_hash_pub(0),
            0,
            "no upload segment: the fallback runs"
        );
    }

    /// What the old `Vu0_LoadRegsAndCall` does on the machine: `lqc2` VF1..16, `CMSAR0 = 0`,
    /// `vcallmsr`; then the 100 quads at the output window.
    fn run_real(c: &mut Cpu, coeffs: &[[u32; 4]; PATCH_QUADS]) -> Vec<[u32; 4]> {
        for (i, q) in coeffs.iter().enumerate() {
            let at = COEFFS + 16 * i as u32;
            put_vec(c, at, *q);
            c.lqc2(1 + i, at);
        }
        c.g[V0][0] = 0;
        c.ctc2(V0, 27);
        c.vcallmsr();
        {
            let vu = &machine_of(&mut c.bus.plat).hw.vu0;
            assert_eq!(vu.errors, 0, "{:?}", vu.last_error);
        }
        (0..GRID_QUADS as u32)
            .map(|i| quad_at(c, VU0_OUTPUT_MEM + 16 * i))
            .collect()
    }

    fn huge(r: &mut Rng) -> u32 {
        let (sign, exp, frac) = (
            r.next_u32() & 0x8000_0000,
            190 + r.next_u32() % 66,
            r.next_u32(),
        );
        sign | (exp << 23) | (frac & 0x7f_ffff)
    }

    fn tiny(r: &mut Rng) -> u32 {
        let (sign, exp, frac) = (r.next_u32() & 0x8000_0000, r.next_u32() % 60, r.next_u32());
        sign | (exp << 23) | (frac & 0x7f_ffff)
    }

    /// 16 coefficient quads: moderate values (0), edge cases (1: zeros, denormals, exponent
    /// 255), overflowing magnitudes (2), underflowing magnitudes (3), or a mix per lane (4).
    /// The `w` lanes are random like the rest.
    fn coeff_set(r: &mut Rng, kind: u32) -> [[u32; 4]; PATCH_QUADS] {
        let mut set = [[0u32; 4]; PATCH_QUADS];
        for v in set.iter_mut().flatten() {
            let class = if kind < 4 { kind } else { r.next_u32() % 4 };
            *v = match class {
                0 => r.f32(100.0),
                1 => r.edge_f32(),
                2 => huge(r),
                _ => tiny(r),
            };
        }
        set
    }

    /// The native grid equals the microprogram (its hand port, run by the machine through
    /// `vcallmsr`) bit for bit, over repeated builds on one machine (so the VF/ACC/VI leftovers
    /// differ from run to run, from a scrambled start).
    #[test]
    fn patch_grid_matches_the_real_microprogram() {
        let mut c = fresh();
        let mut r = Rng(0x5eed_0a2b);
        scramble(&mut c, &mut r);
        elf_image(&mut c);
        install(&mut c);
        for n in 0..60 {
            let set = coeff_set(&mut r, n % 5);
            let real = run_real(&mut c, &set);
            let native = patch_grid(&set.map(vec4));
            for (i, (a, b)) in real.iter().zip(&native).enumerate() {
                assert_eq!(
                    *a,
                    bits(*b),
                    "build {n} (kind {}) quad {i}: microprogram vs native",
                    n % 5
                );
            }
        }
    }

    /// Only `C[3]` set: every quad is `(t_j^3, 2 t_j^3, 4 t_j^3, 1.0)`, whatever the pass and
    /// the `w` lane of the coefficient.
    #[test]
    fn patch_grid_of_one_coefficient() {
        let mut co = [Vec4::default(); PATCH_QUADS];
        co[3] = Vec4 {
            x: VuF32::from_f32(1.0),
            y: VuF32::from_f32(2.0),
            z: VuF32::from_f32(4.0),
            w: VuF32::from_f32(123.0),
        };
        let g = patch_grid(&co);
        for k in 0..GRID {
            for j in 0..GRID {
                let x = BASIS[j].x.to_f32();
                let want = Vec4 {
                    x: VuF32::from_f32(x),
                    y: VuF32::from_f32(2.0 * x),
                    z: VuF32::from_f32(4.0 * x),
                    w: VuF32::ONE,
                };
                assert_eq!(g[GRID * k + j], want, "pass {k} vector {j}");
            }
        }
    }

    /// Where the consumers' operands are staged.
    const STAGE: u32 = DATA + 0x20000;

    fn edge_quad(r: &mut Rng) -> [u32; 4] {
        [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
    }

    fn load_vf(c: &mut Cpu, reg: usize, v: [u32; 4]) {
        put_vec(c, STAGE, v);
        c.lqc2(reg, STAGE);
    }

    fn vu0_data(c: &mut Cpu) -> Vec<u8> {
        let vu = &machine_of(&mut c.bus.plat).hw.vu0;
        assert_eq!(vu.errors, 0, "{:?}", vu.last_error);
        vu.data.clone()
    }

    /// Everything of VU0 the builds can leave different: VF1..31, ACC, VI1..15, Q, P, I, the
    /// flags (as issued and as the next program sees them) and CMSAR0, all random.
    fn randomize_vu0(c: &mut Cpu, seed: u64) {
        let mut r = Rng(seed);
        for k in 1..32 {
            let v = edge_quad(&mut r);
            c.bus.plat.set_vf(k, v);
        }
        let acc = edge_quad(&mut r);
        c.bus.plat.set_acc(acc);
        let vu = &mut machine_of(&mut c.bus.plat).hw.vu0;
        for v in &mut vu.vi[1..16] {
            *v = r.next_u32() as u16;
        }
        vu.q = r.edge_f32();
        vu.p = r.edge_f32();
        vu.i = r.edge_f32();
        vu.status = r.next_u32() & 0xfff;
        vu.vis_status = vu.status;
        vu.mac = r.next_u32() & 0xffff;
        vu.vis_mac = vu.mac;
        vu.clip = r.next_u32() & 0xff_ffff;
        vu.vis_clip = vu.clip;
        vu.cmsar0 = r.next_u32() & 0xffff;
    }

    /// The clip matrix rows (VF10..13) of a box test: the identity with a translation weight
    /// (the box stays in view), or edge cases.
    fn box_matrix(r: &mut Rng, biased: bool) -> [[u32; 4]; 4] {
        if biased {
            let one = 1f32.to_bits();
            let t = ((r.next_u32() % 8) as f32).to_bits();
            [[one, 0, 0, 0], [0, one, 0, 0], [0, 0, one, 0], [0, 0, 0, t]]
        } else {
            [edge_quad(r), edge_quad(r), edge_quad(r), edge_quad(r)]
        }
    }

    /// One EE-side consumer of the microprogram as the game's callers run it (operand loads,
    /// the call, the answer read back; the sequences are the audited ones of the generated
    /// callers): 0 `Nash_Classify*` (0xdb8, VI1 is peeked before the call), 1 `Nash_Collect*`
    /// (0xef0), 2 `Nash_CullNode`'s box test (0x570 by `vcallms`, after the `itof`/`mula`/`madd`
    /// that leave VF15/16.w and ACC.w untouched), 3 `PS2GraphicsMan_ClipTestBox` (0x570 by
    /// `vcallmsr`), 4 `World_IsOccluded` and `Nash_CullNode`'s plane test (0x828 by `vcallmsr`).
    /// `biased` aims the operands at the deep paths (boxes around the origin, planes in front,
    /// small radii). Returns what the caller reads (VI1, VI2).
    fn consume(c: &mut Cpu, kind: u32, seed: u64) -> Vec<u32> {
        let mut r = Rng(seed);
        let biased = r.next_u32() & 1 == 0;
        let f = |x: f32| x.to_bits();
        let a = (r.next_u32() % 5) as f32;
        if biased && kind < 2 {
            // The matrices and planes the scene setters store in the grid window (qw 64..71, 80..99).
            for k in 0..8usize {
                let mut row = [0u32; 4];
                row[k % 4] = f(1.0);
                put_vec(c, VU0_DATA + 16 * (64 + k as u32), row);
            }
            for q in 80..100u32 {
                let mut p = edge_quad(&mut r);
                p[3] = f(1.0 + (r.next_u32() % 100) as f32);
                put_vec(c, VU0_DATA + 16 * q, p);
            }
        }
        let mut seen = Vec::new();
        match kind {
            0 => {
                seen.push(c.bus.plat.read_ctrl(1));
                let (lo, hi, s) = if biased {
                    let s = [
                        r.f32(4.0),
                        r.f32(4.0),
                        r.f32(4.0),
                        f((r.next_u32() % 4) as f32),
                    ];
                    ([f(-a), f(-a), f(-a), f(1.0)], [f(a), f(a), f(a), f(1.0)], s)
                } else {
                    (edge_quad(&mut r), edge_quad(&mut r), edge_quad(&mut r))
                };
                load_vf(c, 20, lo);
                load_vf(c, 21, hi);
                load_vf(c, 22, s);
                c.g[T0][0] = (r.next_u32() % 16) as u64;
                c.ctc2(T0, 14);
                c.vcallms(0xdb8);
                seen.push(c.bus.plat.read_ctrl(1));
            }
            1 => {
                let s = if biased {
                    [
                        r.f32(4.0),
                        r.f32(4.0),
                        r.f32(4.0),
                        f((r.next_u32() % 4) as f32),
                    ]
                } else {
                    edge_quad(&mut r)
                };
                load_vf(c, 22, s);
                c.g[T0][0] = (r.next_u32() % 16) as u64;
                c.ctc2(T0, 14);
                c.vcallms(0xef0);
                seen.push(c.bus.plat.read_ctrl(1));
            }
            2 => {
                let (v1, lo, hi) = if biased {
                    let v1 = [r.next_u32() % 2, r.next_u32() % 2, r.next_u32() % 2, f(1.0)];
                    (
                        v1,
                        [f(-a), f(-a), f(-a), f(1.0)],
                        [f(a), f(a), f(a), f(1.0)],
                    )
                } else {
                    (edge_quad(&mut r), edge_quad(&mut r), edge_quad(&mut r))
                };
                load_vf(c, 1, v1);
                load_vf(c, 2, lo);
                load_vf(c, 3, hi);
                c.vu0().itof(0, 0b1110, 1, 1);
                for (k, row) in box_matrix(&mut r, biased).iter().enumerate() {
                    load_vf(c, 10 + k, *row);
                }
                c.vu0().mula(0b1110, 1, Src::Bc(1, W));
                c.vu0().madd(0b1110, 15, 2, Src::Bc(1, W));
                c.vu0().mula(0b1110, 1, Src::Bc(1, W));
                c.vu0().madd(0b1110, 16, 3, Src::Bc(1, W));
                c.vcallms(0x570);
                seen.push(c.bus.plat.read_ctrl(1));
                seen.push(c.bus.plat.read_ctrl(2));
            }
            3 => {
                let (lo, hi) = if biased {
                    ([f(-a), f(-a), f(-a), f(1.0)], [f(a), f(a), f(a), f(1.0)])
                } else {
                    (edge_quad(&mut r), edge_quad(&mut r))
                };
                load_vf(c, 15, lo);
                load_vf(c, 16, hi);
                for (k, row) in box_matrix(&mut r, biased).iter().enumerate() {
                    load_vf(c, 10 + k, *row);
                }
                c.g[V0][0] = 0x570 >> 3;
                c.ctc2(V0, 27);
                c.vu0().vnop();
                c.vu0().vnop();
                c.vcallmsr();
                seen.push(c.bus.plat.read_ctrl(1));
                seen.push(c.bus.plat.read_ctrl(2));
            }
            4 => {
                for k in 0..5usize {
                    let mut p = edge_quad(&mut r);
                    if biased {
                        p[3] = f(1.0 + (r.next_u32() % 100) as f32);
                    }
                    load_vf(c, 1 + k, p);
                }
                let mut s = edge_quad(&mut r);
                if biased {
                    s[3] = f((r.next_u32() % 4) as f32);
                }
                load_vf(c, 6, s);
                c.g[T0][0] = 0x828 >> 3;
                c.ctc2(T0, 27);
                c.vu0().vnop();
                c.vu0().vnop();
                c.vcallmsr();
                seen.push(c.bus.plat.read_ctrl(1));
            }
            _ => unreachable!(),
        }
        seen
    }

    /// The native build and the microprogram's run leave VU0 in different states (VF1..28, ACC,
    /// VI3/4/5/7, the flags, CMSAR0, Q/P/I as the microprogram leaves them). Two machines start
    /// from the same random VU0 state; one runs the real build (`lqc2` x16, `vcallmsr`), the
    /// other the native one; then the same consumer sequences run on both, each loading its
    /// operands as the callers do. The grid, VI1/VI2 (which the build never writes) and every
    /// consumer answer and VU0 data word must agree, so no consumer reads what the build
    /// leaves. The microprogram runs as its hand port (`install`). It asserts the two machines
    /// really differ in VF1..16 after the build.
    #[test]
    fn a_native_build_leaves_nothing_the_consumers_read() {
        use std::collections::BTreeSet;
        const TRIALS: u32 = 150;
        let mut a = fresh();
        let mut b = fresh();
        elf_image(&mut a);
        elf_image(&mut b);
        install(&mut a);
        install(&mut b);
        let mut r = Rng(0x0c0f_fee5_0a2b);
        let mut ran = [0u32; 5];
        let mut answers = vec![BTreeSet::new(); 5];
        for n in 0..TRIALS {
            let seed = (r.next_u32() as u64) << 32 | r.next_u32() as u64 | 1;
            randomize_vu0(&mut a, seed);
            randomize_vu0(&mut b, seed);
            let set = coeff_set(&mut r, n % 5);
            run_real(&mut a, &set);
            for (i, q) in set.iter().enumerate() {
                put_vec(&mut b, COEFFS + 16 * i as u32, *q);
            }
            vu0_load_regs_and_call(&mut b, Addr(COEFFS));

            let differing = (1..29)
                .filter(|&k| a.bus.plat.vf(k) != b.bus.plat.vf(k))
                .count();
            assert!(
                differing >= 16,
                "trial {n}: the builds leave the same VU0 state ({differing} differ)"
            );
            for k in [1, 2] {
                assert_eq!(
                    a.bus.plat.read_ctrl(k),
                    b.bus.plat.read_ctrl(k),
                    "trial {n}: VI{k} after the build"
                );
            }
            let (da, db) = (vu0_data(&mut a), vu0_data(&mut b));
            assert!(
                da == db,
                "trial {n}: VU0 data after the build, first at quad {}",
                da.iter().zip(&db).position(|(x, y)| x != y).unwrap() / 16
            );

            for step in 0..3 {
                let kind = r.next_u32() % 5;
                let cs = (r.next_u32() as u64) << 32 | r.next_u32() as u64 | 1;
                let sa = consume(&mut a, kind, cs);
                let sb = consume(&mut b, kind, cs);
                assert_eq!(
                    sa, sb,
                    "trial {n} step {step}: consumer {kind} (old build vs native)"
                );
                let (da, db) = (vu0_data(&mut a), vu0_data(&mut b));
                assert!(
                    da == db,
                    "trial {n} step {step}: consumer {kind}: VU0 data, first at quad {}",
                    da.iter().zip(&db).position(|(x, y)| x != y).unwrap() / 16
                );
                ran[kind as usize] += 1;
                answers[kind as usize].insert(sb);
            }
        }
        assert!(ran.iter().all(|&n| n > 0), "every consumer ran: {ran:?}");
        eprintln!(
            "consumer runs {ran:?}, distinct answers {:?}",
            answers.iter().map(|s| s.len()).collect::<Vec<_>>()
        );
    }

    mod boundary {
        use super::*;
        use crate::difftest::fakes;

        const SEEDS: u32 = 120;
        const MAGIC: u64 = 0x5e0a_002b;
        /// Where the wrappers store `v0` (only for a function that returns one), and where they
        /// dump VU0 data memory (the boundary comparison sees RAM only).
        const RES: u32 = DATA + 0x38000;
        const DUMP: u32 = DATA + 0x30000;
        const DST: u32 = DATA + 0x12000;

        fn dump_vu0_data(c: &mut Cpu) {
            for q in 0..256u32 {
                let w = c.bus.read128(VU0_DATA + 16 * q);
                c.bus.write128(DUMP + 16 * q, w);
            }
        }

        /// The function's result (`v0`) and VU0 data memory after the call.
        macro_rules! wrap {
            ($name:ident, $f:expr) => {
                fn $name(c: &mut Cpu) {
                    ($f)(c);
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RES, v);
                    dump_vu0_data(c);
                }
            };
        }

        /// A `void` function: only VU0 data memory after the call. The old copy body leaves
        /// `v0`/`v1` as the last two quads it loaded; no caller reads them.
        macro_rules! wrap_void {
            ($name:ident, $f:expr) => {
                fn $name(c: &mut Cpu) {
                    ($f)(c);
                    dump_vu0_data(c);
                }
            };
        }

        wrap!(new_load, a_vu0_load_regs_and_call);
        wrap_void!(new_copy, a_vu0_copy_output_mem);
        wrap!(new_read, a_vu0_read_vi1);

        fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
            fakes::boundary_mapped(
                typed,
                SEEDS,
                &|c, seed| {
                    let mut r = fakes::machine(c, seed, MAGIC ^ entry as u64, 0);
                    elf_image(c);
                    c.pc = entry;
                    fix(c, &mut r, seed);
                },
                fakes::kernel_map,
                &[],
            );
        }

        /// Random words in the whole VU0 data memory.
        fn scramble_vu0_data(c: &mut Cpu, r: &mut Rng) {
            for q in 0..256u32 {
                let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                put_vec(c, VU0_DATA + 16 * q, v);
            }
        }

        /// The coefficients in RAM (aligned and not), or inside the output window the grid
        /// overwrites, through its mirror, or elsewhere in VU0 data memory (never the basis
        /// quads); every kind of value; the microprogram (its hand port) runs on the old side.
        #[test]
        fn vu0_load_regs_and_call_boundary() {
            run(new_load, 0x0039_1418, &|c, r, seed| {
                scramble_vu0_data(c, r);
                install(c);
                let at = match seed % 7 {
                    0 | 1 => COEFFS,
                    2 => COEFFS + 1 + r.next_u32() % 15,
                    3 => VU0_OUTPUT_MEM + 16 * (r.next_u32() % 85),
                    4 => VU0_OUTPUT_MEM + 0x1000 + 16 * (r.next_u32() % 85),
                    5 => VU0_DATA + 0x8c0 + 16 * (r.next_u32() % 100),
                    _ => VU0_DATA + 0x1a0 + 0x10 * (r.next_u32() % 2),
                };
                let set = coeff_set(r, (seed / 7) % 5);
                for (i, q) in set.iter().enumerate() {
                    put_vec(c, (at & !15) + 16 * i as u32, *q);
                }
                let hi = if seed % 3 == 0 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A1][0] = hi | at as u64;
            });
        }

        /// Destinations in RAM (aligned and not), the window itself, ahead of it and behind it
        /// (overlapping copies), its mirrors, across the end of data memory; garbage above the
        /// low 32 bits of the destination register.
        #[test]
        fn vu0_copy_output_mem_boundary() {
            run(new_copy, 0x0039_1480, &|c, r, seed| {
                scramble_vu0_data(c, r);
                let q = r.next_u32() % 100 + 1;
                let dst = match seed % 9 {
                    0 | 1 => DST,
                    2 => DST + 1 + r.next_u32() % 15,
                    3 => VU0_OUTPUT_MEM,
                    4 => VU0_OUTPUT_MEM + 16 * q,
                    5 => VU0_OUTPUT_MEM - 16 * q.min(32),
                    6 => VU0_OUTPUT_MEM + 0x1000 + 16 * (q % 40),
                    7 => VU0_DATA + 0xf00 + 16 * (q % 16),
                    _ => VU0_DATA + 16 * (r.next_u32() % 256),
                };
                let hi = if seed % 2 == 0 {
                    0
                } else {
                    (r.next_u32() as u64) << 32
                };
                c.g[A1][0] = hi | dst as u64;
            });
        }

        /// VI1 of any 16-bit value (written through the same `ctc2`).
        #[test]
        fn vu0_read_vi1_boundary() {
            run(new_read, 0x0039_14f8, &|c, r, seed| {
                let v = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000,
                    3 => 0xffff,
                    _ => r.next_u32(),
                };
                c.g[T0][0] = v as u64;
                c.ctc2(T0, 1);
            });
        }
    }
}

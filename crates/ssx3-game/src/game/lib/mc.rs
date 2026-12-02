//! `src/lib/mc.cpp`: hand-written memory card (`libmc_*`, `sceMc*`) replacements.

use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0040_9b60, libmc_get_rpc_buffers, "libmc_GetRpcBuffers"),
    (0x0040_a7d0, libmc_chdir_callback, "libmc_ChdirCallback"),
    (0x0040_a320, libmc_delay_alarm, "libmc_DelayAlarmHandler"),
];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {

    pub(super) use crate::game::lib::libc::callee::MEMCPY;

    pub(super) use crate::game::lib::libc::callee::STRLEN;
}

/// Delay-thread semaphore id (read by `libmc_DelayThread` itself).
#[cfg(test)]
pub(crate) const LIBMC_DELAY_SEMA: u32 = 0x0045_33c8;

/// Memory-card RPC client block (all `sceMc*` share it); +0x24 is the
/// up word (0: every `sceMc*` returns -100).
#[cfg(test)]
pub(crate) const LIBMC_CLIENT: u32 = 0x0052_71c0;

/// `void libmc_ChdirCallback(char *pwd)` (0x40a7d0): `sceMcChdir`'s RPC end
/// callback. When `pwd` is non-null, copies the directory string the IOP left
/// in the uncached buffer at `0x527780` into `pwd` (at most 0x3ff bytes) and
/// NUL-terminates it.
pub fn libmc_chdir_callback(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x40);
        c.sd(frame.at(c, 0x10), c.g[S1][0]);
        c.sd(frame.at(c, 0x30), c.g[RA][0]);
        c.g[S1][0] = c.g[A0][0];
        c.sd(frame.at(c, 0x20), c.g[S2][0]);
        c.sd(frame.at(c, 0), c.g[S0][0]);
        if c.g[S1][0] != 0 {
            c.cycles += 9;
            c.g[S2][0] = 0x520000;
            c.g[V0][0] = 0x20000000;
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x7780));
            c.g[S0][0] = c.g[V1][0] | c.g[V0][0];
            c.g[RA][0] = sx(0x0040_a804);
            c.g[A0][0] = c.g[S0][0];
            callee::STRLEN.call(c, 0x0040_a804)?;
            c.g[V0][0] = (c.g[V0][0] < 0x400u64) as u64;
            if c.g[V0][0] == 0 {
                c.g[S0][0] = 0x3ff;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0040_a818);
                c.g[A0][0] = c.g[S0][0];
                callee::STRLEN.call(c, 0x0040_a818)?;
                c.g[S0][0] = c.g[V0][0];
            }
            c.cycles += 8;
            c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x7780));
            c.g[A1][0] = 0x20000000;
            c.g[A1][0] = c.g[V0][0] | c.g[A1][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x0040_a834);
            c.g[A2][0] = c.g[S0][0];
            callee::MEMCPY.call(c, 0x0040_a834)?;
            c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[S0][0] as u32));
            c.sb(c.g[V1][0] as u32, 0u64);
        }
        c.cycles += 6;
        frame.restore_ra(c, 0x30);
        c.g[S2][0] = c.ld(frame.at(c, 0x20));
        c.g[S1][0] = c.ld(frame.at(c, 0x10));
        c.g[S0][0] = c.ld(frame.at(c, 0));
        frame.close(c);
        Ok(())
    })
}

/// `void *libmc_GetRpcBuffers(int *buf_out, int *func_out)` (0x409b60): hand
/// libmc state to the caller: `*buf_out` gets the RPC receive buffer
/// (`0x528780`) and `*func_out` the address of the last-function word
/// (`0x4533c0`); the libmc sema id (`*0x4533c4`) is latched at receive buffer
/// `+ 0x3c`. Returns the RPC client block (`0x5271c0`). A leaf: no calls, no
/// branches.
pub fn libmc_get_rpc_buffers(c: &mut Cpu) {
    c.cycles += 12;
    c.g[A2][0] = 0x530000;
    c.g[V0][0] = 0x450000;
    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x7880));
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x33c0));
    Addr(c.g[A0][0] as u32).sw(c, c.g[A2][0]);
    Addr(c.g[A1][0] as u32).sw(c, c.g[V0][0]);
    c.g[A0][0] = 0x450000;
    c.g[V0][0] = 0x520000;
    c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x33c4)).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x71c0));
    let ra = c.g[RA][0] as u32;
    Addr((c.g[A2][0] as u32).wrapping_add(0x3c)).sw(c, c.g[V1][0]);
    c.pc = ra;
}

pub(crate) const ALARM_CALL_SIGNAL_SEMA: Callee = Callee {
    addr: 0x0042_3dd0,
    f: ee::s15::iSignalSema,
};

/// `void libmc_DelayAlarmHandler(alarmId, ticks, sema)` (0x40a320): signals the
/// semaphore (the third argument) through `iSignalSema`.
pub fn libmc_delay_alarm(c: &mut Cpu) {
    c.cycles += 2;
    c.g[A0][0] = c.g[A2][0];
    c.pc = ALARM_CALL_SIGNAL_SEMA.addr;
    (ALARM_CALL_SIGNAL_SEMA.f)(c);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::ee;
    use super::*;
    use crate::difftest::check;
    use crate::difftest::elf_image;
    use crate::difftest::events::driven;
    use crate::difftest::require_paths;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::game::lib::sif::tests::SIF_RPC_POOL_COUNT;
    use crate::game::lib::sif::MRPC_POOL;
    use ssx3_ee_rt::Cpu;

    /// Last RPC function id (written on success, e.g. 2/3/4/5/6, 11, 20).
    pub(crate) const LIBMC_LAST_FN: u32 = 0x0045_33c0;

    /// Main libmc semaphore id.
    pub(crate) const LIBMC_MAIN_SEMA: u32 = 0x0045_33c4;

    /// `LIBMC_CLIENT + 0x24`: nonzero once the RPC is bound.
    pub(crate) const LIBMC_RPC_READY: u32 = 0x0052_71e4;

    /// Chdir reply path in RAM (`libmc_ChdirCallback` copies it from the
    /// uncached alias `0x2052_7780`).
    pub(crate) const CHDIR_REPLY: u32 = 0x0052_7780;

    /// ChdirCallback: null destination (early return), empty and short
    /// reply paths, and 0x400- and 0x410-byte ones (both cap the copy at
    /// 0x3ff). Fully covered.
    #[test]
    fn libmc_chdir_callback_matches() {
        let mc_chdir_callback_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            mc_rpc_setup(c, seed, 0x0040_a7d0);
            c.pc = 0x0040_a7d0;
            if seed % 4 == 0 {
                c.g[A0][0] = 0;
            } else {
                c.g[A0][0] = CHDIR_DST as u64;
                let path: Vec<u8> = match seed % 4 {
                    1 => b"".to_vec(),
                    2 => b"BA-DATA".to_vec(),
                    _ => vec![b'P'; [0x400, 0x410][seed as usize / 4 % 2]],
                };
                for (i, b) in path.iter().enumerate() {
                    c.bus.write8(CHDIR_REPLY + i as u32, *b);
                }
                c.bus.write8(CHDIR_REPLY + path.len() as u32, 0);
            }
        };
        check(
            ee::s15::f_0040a7d0__generated,
            libmc_chdir_callback,
            200,
            mc_chdir_callback_call,
        );
        require_paths(
            ee::s15::f_0040a7d0__generated,
            200,
            &[13, 123],
            mc_chdir_callback_call,
        );
    }

    /// GetRpcBuffers: leaf, fully covered (both outs written, the delay
    /// sema id latched at send + 0x3c, for several sema words).
    #[test]
    fn libmc_get_rpc_buffers_matches() {
        let mc_get_rpc_buffers_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            mc_setup(c, seed, 0x0040_9b60);
            c.g[A0][0] = (DATA + 0x3020) as u64;
            c.g[A1][0] = (DATA + 0x3024) as u64;
            c.bus.write32(LIBMC_MAIN_SEMA, 0x100 + seed);
        };
        check(
            ee::s15::f_00409b60__generated,
            libmc_get_rpc_buffers,
            200,
            mc_get_rpc_buffers_call,
        );
        require_paths(
            ee::s15::f_00409b60__generated,
            200,
            &[12],
            mc_get_rpc_buffers_call,
        );
    }

    driven!(gen_sce_mc_sync, ee::s15::f_0040a360__generated);

    /// `memcpy` destination for the `libmc_ChdirCallback` test.
    pub(crate) const CHDIR_DST: u32 = DATA + 0x900;

    /// Fresh libmc state: scrambled regs, game gp, `pc` at `entry`, the
    /// RPC marked unbound and the sema/result words cleared. No SIF
    /// packets either, so a real `sceSifCallRpc` fails fast (-1) instead
    /// of talking to the IOP.
    pub(crate) fn mc_setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = Rng(0x0040_9c48 ^ (seed as u64) << 12 ^ entry as u64);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        // No free SIF packets: the RPC calls fail fast.
        c.bus.write32(0x0052_d688, 0);
        c.bus.write32(LIBMC_RPC_READY, 0);
        c.bus.write32(LIBMC_MAIN_SEMA, 0);
        c.bus.write32(LIBMC_DELAY_SEMA, 0);
        c.bus.write32(LIBMC_LAST_FN, 0);
        r
    }

    /// Common fixture: ELF image (format strings, tables), scrambled
    /// registers, game-like gp, the SIF RPC pool drained (the real
    /// `sceSifCallRpc` fails fast with -1), the MC client down, and the
    /// SIF packet pool zeroed. Each test raises what its seeds need.
    pub(crate) fn mc_rpc_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x0040_b6d0 ^ (seed as u64) << 12 ^ salt);
        elf_image(c);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(SIF_RPC_POOL_COUNT, 0);
        c.bus.write32(LIBMC_CLIENT + 0x24, 0);
        c.bus.write32(MRPC_POOL, 0);
        c.bus.write32(MRPC_POOL + 4, 0);
        c.bus.write32(MRPC_POOL + 8, 0);
        r
    }

    driven!(sce_mc_write_gen_driven, ee::s15::f_0040a1a8__generated);

    use crate::difftest::fakes::machine;
    pub(crate) use crate::game::seg::seg_2fe810::tests::oc1592_arm;

    pub(crate) use crate::game::seg::seg_2fe810::tests::oc1592_install;

    pub(crate) fn oc1592_alarm_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x1598, 1);
        oc1592_arm(c, seed);
        c.g[A2][0] = (seed as u64) * 3 + 1;
    }

    #[test]
    fn libmc_delay_alarm_matches() {
        oc1592_install();
        check(
            ee::s15::f_0040a320__generated,
            libmc_delay_alarm,
            16,
            &oc1592_alarm_setup,
        );
    }
}

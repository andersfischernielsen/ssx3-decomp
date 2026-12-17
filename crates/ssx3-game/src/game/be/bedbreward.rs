//! `src/be/bedbreward.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Frame;

pub(crate) use crate::game::fe::feasyncfile::at_5 as at;
pub(crate) use crate::game::fe::feasyncfile::gp_16 as gp;
pub(crate) use crate::game::fe::feasyncfile::lw_6 as lw;
pub(crate) use crate::game::world::world::oc435_callee;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {

    /// `operator delete(p)` (`__builtin_delete`).
    pub const OPERATOR_DELETE: u32 = 0x0031_7e50;

    /// `memset(dst, value, size)` (`EA_MemSet`).
    pub const EA_MEMSET: u32 = 0x003e_6448;
}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::BOLT_FILE_ACQUIRE;

    pub(crate) use crate::game::fe::feasyncfile::callee::REWARDS_FILE_PARSE;
}

/// `__builtin_delete(0x317e50)`, cross-shard (through the function table).
pub(crate) const BUILTIN_DELETE_ADDR: u32 = 0x0031_7e50;

// ---------------------------------------------------------------------------
// More back-end singletons, character profiles and economy.

// ---------------------------------------------------------------------------
// Reward database.

/// `void cBERewardDB_init(cBERewardDB* db, int use_file)` (0x15ad58): with a
/// bolt-file name given, acquire the bolt file for that rider; otherwise load
/// and parse the rewards file. Store the result in the database's first word.
pub fn rewards_file_load(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x40);
        'end: {
            'named: {
                c.cycles += 7;
                frame.save(c, S2, 0x30);
                frame.save(c, S0, 0x20);
                c.g[S2][0] = c.g[A0][0];
                frame.save(c, S1, 0x10);
                let t = c.g[A1][0] != 0;
                frame.save_ra(c, 0);
                if t {
                    break 'named;
                }
                c.cycles += 19;
                c.g[RA][0] = sx(0x0015_ad7c);
                c.g[A0][0] = lw(c, gp(c, -0x1e80));
                call_ptr(c, 0x0031_7f60, 0x0015_ad7c)?;
                c.g[S1][0] = c.g[V0][0];
                c.g[A1][0] = sx(0x0046_0000);
                c.g[A3][0] = 0;
                c.g[A1][0] = sx(0x0045_ab78);
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0015_ad98);
                c.g[A2][0] = 0;
                call_ptr(c, 0x0031_7e30, 0x0015_ad98)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A0][0] = lw(c, gp(c, -0x1e80));
                c.g[A2][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0015_adac);
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, 0x003e_1bb8, 0x0015_adac)?;
                c.g[A1][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0015_adb8);
                c.g[A0][0] = c.g[S2][0];
                callee::REWARDS_FILE_PARSE.call(c, 0x0015_adb8)?;
                c.g[V0][0] = sx(0xffff_ffff);
                break 'end;
            }
            c.cycles += 9;
            c.g[V0][0] = lw(c, gp(c, -0x848));
            c.g[T0][0] = c.g[A1][0];
            c.g[A2][0] = lw(c, gp(c, -0x1e80));
            c.g[A1][0] = 0;
            c.g[A0][0] = lw(c, at(c.g[V0][0], 0x7c));
            c.g[A3][0] = 0xa;
            c.g[T1][0] = 0;
            c.g[RA][0] = sx(0x0015_ade4);
            c.g[A0][0] = sx(at(c.g[A0][0], 0x1a70));
            callee::BOLT_FILE_ACQUIRE.call(c, 0x0015_ade4)?;
            break 'end;
        }
        c.cycles += 7;
        Addr(c.g[S2][0] as u32).sw(c, c.g[V0][0]);
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `RewardsFile_Unload` (0x0015ae00).
//
// `void RewardsFile::Unload(RewardsFile* self)`: drop the open sound handle
// from the BE sound object, free the loaded data and clear the file record.

/// `void RewardsFile_Load(RewardsFile **out, int a1)` (0x15ad58): with `a1 == 0`
/// reads the rewards file (size 0x317f60, buffer 0x317e30, load 0x3e1bb8) and
/// parses it (`RewardsFile_Parse(out, data)`), result -1; otherwise starts the
/// async bolt file acquire (0x19da10, world + 0x7c + 0x1a70); stores the
/// result in `*out`. Frame 0x40 (s0..s2).
pub fn rewards_file_load_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S2, 0x10);
        frame.save(c, S0, 0x30);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x20);
        let async_load = c.g[A1][0] != 0;
        frame.save_ra(c, 0);
        if !async_load {
            c.cycles += 19;
            c.g[A0][0] = Addr(r32(c, GP).wrapping_sub(0x1e80)).lw(c);
            call_ptr(c, 0x0031_7f60, 0x0015_ad7c)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A1][0] = 0x46_0000;
            c.g[A3][0] = 0;
            c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0x5488));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = 0;
            call_ptr(c, 0x0031_7e30, 0x0015_ad98)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A0][0] = Addr(r32(c, GP).wrapping_sub(0x1e80)).lw(c);
            c.g[A2][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x003e_1bb8, 0x0015_adac)?;
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S2][0];
            oc435_callee!(0x0015_a818, ee::s01::RewardsFile_Parse).call(c, 0x0015_adb8)?;
            c.g[V0][0] = u64::MAX;
        } else {
            c.cycles += 9;
            c.g[V0][0] = Addr(r32(c, GP).wrapping_sub(0x848)).lw(c);
            c.g[T0][0] = c.g[A1][0];
            c.g[A2][0] = Addr(r32(c, GP).wrapping_sub(0x1e80)).lw(c);
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x7c)).lw(c);
            c.g[A3][0] = 0xa;
            c.g[T1][0] = 0;
            c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x1a70));
            call_ptr(c, 0x0019_da10, 0x0015_ade4)?;
        }
        c.cycles += 7;
        Addr(r32(c, S2)).sw(c, c.g[V0][0]);
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `BEScoreInt_DestroyInstance` (0x15c738), `cBEScoreInterface_purgeInterface`.
//
// `void BEScoreInt_DestroyInstance(void)`: `delete` the score interface
// singleton kept at `gp - 0x1ea8`, then clear that slot.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) fn call_setup(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        const RET: u64 = 0x0012_3450;
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = RET;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, RET as u32, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// The main heap's arena over 256 KiB of test RAM.
    pub(crate) fn alloc_ready(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[GP][0] = GAME_GP as u64;
        call_setup(
            c,
            0x0031_ff60,
            ssx3_ee::s10::f_0031ff60,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        c.bus.write32(GAME_GP + 0xdd8, 1);
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }
}

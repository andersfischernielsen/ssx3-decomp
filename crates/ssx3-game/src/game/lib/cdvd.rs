//! `src/lib/cdvd.cpp`: hand-written CD/DVD (`libcdvd_*`, `sceCd*`) replacements.

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0040_0d58, sce_cd_poff_callback, "sceCdPOffCallback"),
    (
        0x0040_0dd8,
        libcdvd_poff_cmd_handler,
        "libcdvd_POffCmdHandler",
    ),
    (
        0x0040_0e30,
        libcdvd_install_poff_handler,
        "libcdvd_InstallPOffHandler",
    ),
    (0x0040_11c0, sce_cd_search_file, "sceCdSearchFile"),
    (
        0x0040_09a8,
        libcdvd_callback_thread,
        "libcdvd_CallbackThread",
    ),
];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `libcdvd_InstallPOffHandler` (`0x0040_0e30`).
    pub(crate) const INSTALL_POFF: Callee = Callee {
        addr: 0x0040_0e30,
        f: ee::s15::libcdvd_InstallPOffHandler,
    };

    /// `sceCdLayerSearchFile` (`0x0040_0ea8`).
    pub(crate) const LAYER_SEARCH_FILE: Callee = Callee {
        addr: 0x0040_0ea8,
        f: ee::s15::sceCdLayerSearchFile,
    };

    /// `iSignalSema` (`0x0042_3dd0`).
    pub(crate) const ISIGNAL_SEMA: Callee = Callee {
        addr: 0x0042_3dd0,
        f: ee::s15::iSignalSema,
    };

    /// `sceSifAddCmdHandler` (`0x0042_6020`).
    pub(crate) const ADD_CMD_HANDLER: Callee = Callee {
        addr: 0x0042_6020,
        f: ee::s15::sceSifAddCmdHandler,
    };

    pub(crate) use crate::game::lib::kernel::DINTR;

    pub(super) use crate::game::lib::sif::callee::EINTR;
}

/// `int libcdvd_InstallPOffHandler(void)` (0x400e30): raise the
/// power-off handler flag and install `libcdvd_POffCmdHandler` as the SIF
/// command handler, re-enabling interrupts when they were on. Returns 1.
pub fn libcdvd_install_poff_handler(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x40);
        c.sd(frame.at(c, 0x20), c.g[S2][0]);
        c.sd(frame.at(c, 0x10), c.g[S1][0]);
        c.g[S2][0] = 0x1;
        c.g[S1][0] = 0x450000;
        c.sd(frame.at(c, 0), c.g[S0][0]);
        c.sd(frame.at(c, 0x30), c.g[RA][0]);
        c.g[RA][0] = sx(0x0040_0e54);
        c.sw((c.g[S1][0] as u32).wrapping_add(0x1624), c.g[S2][0]);
        callee::DINTR.call(c, 0x0040_0e54)?;
        c.g[A1][0] = 0x400000;
        c.g[A0][0] = 0xffff_ffff_8000_0000;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0xdd8));
        c.g[A0][0] |= 0x12;
        c.g[RA][0] = sx(0x0040_0e70);
        c.g[A2][0] = 0u64;
        callee::ADD_CMD_HANDLER.call(c, 0x0040_0e70)?;
        let ints_were_off = c.g[S0][0] == 0;
        c.g[V0][0] = 0x450000;
        if !ints_were_off {
            c.cycles += 3;
            c.g[RA][0] = sx(0x0040_0e80);
            callee::EINTR.call(c, 0x0040_0e80)?;
            c.g[V0][0] = 0x450000;
        }
        c.cycles += 9;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x1624), 0u64);
        c.sw((c.g[V0][0] as u32).wrapping_add(0x1640), c.g[S2][0]);
        frame.restore_ra(c, 0x30);
        c.g[V0][0] = 0x1;
        c.g[S2][0] = c.ld(frame.at(c, 0x20));
        c.g[S1][0] = c.ld(frame.at(c, 0x10));
        c.g[S0][0] = c.ld(frame.at(c, 0));
        frame.close(c);
        Ok(())
    })
}

/// `void libcdvd_POffCmdHandler(void)` (0x400dd8): the power-off SIF command
/// handler. When a callback is installed (`*0x5264c8`) and the `0x451624`
/// word is clear, calls it with `*0x5264d0` as its argument and the saved
/// `gp` (`*0x5264cc`) loaded, restoring `gp` after. Returns no value of its
/// own: `v0` is the callback's result or scratch.
pub fn libcdvd_poff_cmd_handler(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        c.g[V0][0] = 0x520000;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64c8));
        c.sd(frame.at(c, 0x10), c.g[RA][0]);
        let no_callback = c.g[A1][0] == 0;
        c.sd(frame.at(c, 0), c.g[S0][0]);
        if no_callback {
            c.cycles += 1;
            frame.restore_ra(c, 0x10);
            c.cycles += 3;
            c.g[S0][0] = c.ld(frame.at(c, 0));
            frame.close(c);
            return Ok(());
        }
        c.cycles += 4;
        c.g[V0][0] = 0x450000;
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1624));
        let suppress = c.g[V1][0] != 0;
        frame.restore_ra(c, 0x10);
        if suppress {
            c.cycles += 3;
            c.g[S0][0] = c.ld(frame.at(c, 0));
            frame.close(c);
            return Ok(());
        }
        c.cycles += 7;
        c.g[V0][0] = 0x520000;
        c.g[S0][0] = c.g[GP][0];
        c.g[GP][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64cc));
        c.g[V1][0] = 0x520000;
        let target = c.g[A1][0] as u32;
        c.g[RA][0] = sx(0x0040_0e18);
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x64d0));
        call_ptr(c, target, 0x0040_0e18)?;
        c.g[GP][0] = c.g[S0][0];
        c.cycles += 1;
        frame.restore_ra(c, 0x10);
        c.cycles += 3;
        c.g[S0][0] = c.ld(frame.at(c, 0));
        frame.close(c);
        Ok(())
    })
}

/// `int sceCdPOffCallback(int a0, int a1)` (0x400d58): install the
/// power-off callback pair, returning the previously installed handler.
/// Installs the SIF handler first when the `0x451640` word says it is not.
pub fn sce_cd_poff_callback(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 0x450000;
        c.sd(frame.at(c, 0x20), c.g[S2][0]);
        c.sd(frame.at(c, 0), c.g[S0][0]);
        c.g[S2][0] = c.g[A0][0];
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1640));
        c.g[S0][0] = c.g[A1][0];
        c.sd(frame.at(c, 0x30), c.g[RA][0]);
        let installed = (c.g[V1][0] as i64) >= 0;
        c.sd(frame.at(c, 0x10), c.g[S1][0]);
        if !installed {
            c.cycles += 2;
            c.g[RA][0] = sx(0x0040_0d88);
            callee::INSTALL_POFF.call(c, 0x0040_0d88)?;
        }
        c.cycles += 11;
        c.g[RA][0] = sx(0x0040_0d90);
        callee::DINTR.call(c, 0x0040_0d90)?;
        c.g[A1][0] = 0x520000;
        c.g[A0][0] = 0x520000;
        c.g[S1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x64c8));
        c.g[V1][0] = 0x520000;
        c.sw((c.g[A0][0] as u32).wrapping_add(0x64d0), c.g[S0][0]);
        c.sw((c.g[A1][0] as u32).wrapping_add(0x64c8), c.g[S2][0]);
        c.sw((c.g[V1][0] as u32).wrapping_add(0x64cc), c.g[GP][0]);
        let first_install = c.g[V0][0] == 0;
        c.g[V0][0] = c.g[S1][0];
        if !first_install {
            c.cycles += 3;
            c.g[RA][0] = sx(0x0040_0dbc);
            callee::EINTR.call(c, 0x0040_0dbc)?;
            c.g[V0][0] = c.g[S1][0];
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

/// `int sceCdSearchFile(cd_file *file, const char *name)` (0x4011c0): layer-0
/// file search: calls `sceCdLayerSearchFile(file, name, 0)` and returns its
/// result.
pub fn sce_cd_search_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        c.sd(frame.at(c, 0), c.g[RA][0]);
        c.g[RA][0] = sx(0x0040_11d0);
        c.g[A2][0] = 0u64;
        callee::LAYER_SEARCH_FILE.call(c, 0x0040_11d0)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void libcdvd_CallbackThread(void)` (0x4009a8): the libcdvd callback thread.
/// Waits on its semaphore, exits (and deletes) itself when the request word is
/// -1, otherwise optionally prints the pending callback, runs the registered
/// callback with the saved argument (swapping in its `gp`) and clears the
/// busy flag.
pub fn libcdvd_callback_thread(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[FP][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[S7][0]);
        c.g[FP][0] = 0x520000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S6][0]);
        c.g[S7][0] = 0x450000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[S5][0]);
        c.g[S6][0] = 0x490000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[S4][0]);
        c.g[S5][0] = 0x520000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S3][0]);
        c.g[S4][0] = 0x450000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S2][0]);
        c.g[S3][0] = 0x450000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
        c.g[S2][0] = 0x520000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[RA][0]);
        c.g[S1][0] = 0x450000;
        c.sd(c.g[SP][0] as u32, c.g[S0][0]);
        c.g[V0][0] = 0x450000;
        'l_4009f8: loop {
            'b_400a2c: {
                c.cycles += 6;
                c.g[RA][0] = sx(0x00400a00);
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1620));
                Callee {
                    addr: 0x00423de0,
                    f: ee::s15::WaitSema,
                }
                .call(c, 0x00400a00)?;
                c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x1658));
                c.g[V0][0] = 0xffffffffffffffff;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x1610));
                if t {
                    break 'b_400a2c;
                } else {
                    c.cycles += 7;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1634), 0u64);
                    c.g[V0][0] = 0x450000;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x1658), 0u64);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1614), 0u64);
                    c.g[RA][0] = sx(0x00400a28);
                    c.sw((c.g[FP][0] as u32).wrapping_add(0x64d4), 0u64);
                    Callee {
                        addr: 0x00423be0,
                        f: ee::s15::ExitDeleteThread,
                    }
                    .call(c, 0x00400a28)?;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x1610));
                    break 'b_400a2c;
                }
            }
            'b_400a40: {
                c.cycles += 2;
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x79e0));
                if t {
                    break 'b_400a40;
                } else {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x64c0));
                    c.g[RA][0] = sx(0x00400a40);
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x165c));
                    Callee {
                        addr: 0x00425c60,
                        f: ee::s15::scePrintf,
                    }
                    .call(c, 0x00400a40)?;
                    break 'b_400a40;
                }
            }
            'b_400a6c: {
                c.cycles += 3;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x64c0));
                let t = c.g[V1][0] == 0u64;

                if t {
                    break 'b_400a6c;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x165c));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        break 'b_400a6c;
                    } else {
                        c.cycles += 5;
                        c.g[S0][0] = c.g[GP][0];
                        c.g[GP][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x64c4));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x00400a68);
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x165c));
                        call_ptr(c, t, 0x00400a68)?;
                        c.g[GP][0] = c.g[S0][0];
                        break 'b_400a6c;
                    }
                }
            }
            c.cycles += 3;
            c.sw((c.g[S3][0] as u32).wrapping_add(0x1634), 0u64);
            let t = true;
            c.g[V0][0] = 0x450000;
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x004009f8);
                }
                continue 'l_4009f8;
            } else {
                c.pc = 0x0040_0a78;
                ee::s15::sceCdInitEeCB(c);
                return Ok(());
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::ee;
    use super::*;
    use crate::difftest::check;
    use crate::difftest::elf_image;
    use crate::difftest::events::driven;
    use crate::difftest::fakes::machine;
    use crate::difftest::require_paths;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    driven!(gen_libcdvd_disk_ready_old, ee::s15::f_004019f8__generated);

    /// InstallPOffHandler: interrupts on/off on entry (EIntr tail or
    /// not). Always returns 1.
    #[test]
    fn libcdvd_install_poff_handler_matches() {
        let cdvd_install_poff_handler_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            cd_setup(c, seed, 0x0040_0e30);
            if seed % 2 == 0 {
                c.cop0[12] &= !0x1_0000;
            } else {
                c.cop0[12] |= 0x1_0000;
            }
        };
        check(
            ee::s15::f_00400e30__generated,
            libcdvd_install_poff_handler,
            200,
            cdvd_install_poff_handler_call,
        );
        require_paths(
            ee::s15::f_00400e30__generated,
            200,
            &[44, 60],
            cdvd_install_poff_handler_call,
        );
    }

    driven!(gen_libcdvd_ncmd_pre_check, ee::s15::f_004011e0__generated);

    /// POffCmdHandler: disarmed (0x520000), suppressed (flag word) and
    /// callback (0, via the 0x1406c0 leaf) legs.
    #[test]
    fn libcdvd_poff_cmd_handler_matches() {
        let cdvd_poff_cmd_handler_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            cd_setup(c, seed, 0x0040_0dd8);
            match seed % 3 {
                0 => c.bus.write32(0x0052_64c8, 0),
                1 => {
                    c.bus.write32(0x0052_64c8, 0x0014_06c0);
                    c.bus.write32(0x0052_64d0, DATA + 0x300);
                    c.bus.write32(0x0045_1624, 0);
                }
                _ => {
                    c.bus.write32(0x0052_64c8, 0x0014_06c0);
                    c.bus.write32(0x0045_1624, 1);
                }
            }
        };
        check(
            ee::s15::f_00400dd8__generated,
            libcdvd_poff_cmd_handler,
            200,
            cdvd_poff_cmd_handler_call,
        );
        require_paths(
            ee::s15::f_00400dd8__generated,
            200,
            &[10, 13, 23],
            cdvd_poff_cmd_handler_call,
        );
    }

    driven!(gen_libcdvd_scmd_pre_check, ee::s15::f_004014f8__generated);

    driven!(gen_sce_cd_disk_ready, ee::s15::f_00401bf0__generated);

    driven!(gen_sce_cd_layer_search_file, ee::s15::f_00400ea8__generated);

    /// POffCallback: install-needed/skipped crossed with old-handler
    /// empty/set (EIntr tail or not). Returns the old handler.
    #[test]
    fn sce_cd_poff_callback_matches() {
        let cd_poff_callback_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            cd_setup(c, seed, 0x0040_0d58);
            if seed % 3 == 0 {
                c.bus.write32(0x0045_1640, 0xffff_ffff);
            }
            if seed % 2 == 0 {
                c.bus.write32(0x0052_64c8, 0x0014_06c0);
            }
            if seed % 4 == 1 {
                c.cop0[12] &= !0x1_0000;
            } else {
                c.cop0[12] |= 0x1_0000;
            }
            c.g[A0][0] = (DATA + 0x300) as u64;
            c.g[A1][0] = (DATA + 0x310) as u64;
        };
        check(
            ee::s15::f_00400d58__generated,
            sce_cd_poff_callback,
            200,
            cd_poff_callback_call,
        );
        require_paths(
            ee::s15::f_00400d58__generated,
            200,
            &[35, 51, 81, 113],
            cd_poff_callback_call,
        );
    }

    /// SearchFile: layer-0 search; filename shapes as in LayerSearchFile.
    #[test]
    fn sce_cd_search_file_matches() {
        let cd_search_file_call: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            cd_setup(c, seed, 0x0040_11c0);
            cd_filename(c, seed);
            c.g[A0][0] = (DATA + 0x800) as u64;
            c.g[A1][0] = (DATA + 0x200) as u64;
        };
        check(
            ee::s15::f_004011c0__generated,
            sce_cd_search_file,
            200,
            cd_search_file_call,
        );
        require_paths(
            ee::s15::f_004011c0__generated,
            200,
            &[1425, 1436, 3728],
            cd_search_file_call,
        );
    }

    /// Filename shapes for the search tests: empty, short, and longer than
    /// the 0x100-byte copy window (covers the truncation store).
    pub(crate) fn cd_filename(c: &mut Cpu, seed: u32) {
        match seed % 3 {
            0 => c.bus.write8(DATA + 0x200, 0),
            1 => {
                c.bus.write8(DATA + 0x200, b'A');
                c.bus.write8(DATA + 0x201, 0);
            }
            _ => {
                for i in 0..0x100 {
                    c.bus.write8(DATA + 0x200 + i, b'B');
                }
            }
        }
    }

    /// libcdvd fixture: a real kernel sema (created before the scramble)
    /// planted at the libcdvd sema words, bind-skip flags cleared, debug
    /// off, printf formats NULled. Individual tests override per seed.
    pub(crate) fn cd_setup(c: &mut Cpu, seed: u32, entry: u32) {
        c.bus.write32(DATA + 0x5000, 0);
        c.bus.write32(DATA + 0x5004, 1);
        c.bus.write32(DATA + 0x5008, 1);
        c.bus.write32(DATA + 0x500c, 0);
        c.bus.write32(DATA + 0x5010, 0);
        c.bus.write32(DATA + 0x5014, 0);
        c.g[A0][0] = (DATA + 0x5000) as u64;
        ee::s15::CreateSema(c);
        let id = c.g[V0][0] as u32;
        let mut r = Rng(0x0040_0000 ^ (seed as u64).wrapping_mul(0x9e37_79b9) ^ entry as u64);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        c.bus.write32(0x0045_1628, id);
        c.bus.write32(0x0045_162c, id);
        c.bus.write32(0x0045_1630, id);
        c.bus.write32(0x0045_1620, id);
        c.bus.write32(0x0045_1610, 0);
        c.bus.write32(0x0045_1614, 0);
        c.bus.write32(0x0045_1624, 0);
        c.bus.write32(0x0045_1634, 0);
        c.bus.write32(0x0045_1638, 0);
        c.bus.write32(0x0045_1640, 0);
        c.bus.write32(0x0045_163c, 0);
        c.bus.write32(0x0045_1644, 0);
        c.bus.write32(0x0045_1648, 0);
        c.bus.write32(0x0045_164c, 0);
        c.bus.write32(0x0045_1650, 0);
        c.bus.write32(0x0045_1654, 0);
        c.bus.write32(0x0045_1658, 0);
        c.bus.write32(0x0045_1680, 0);
        c.bus.write32(0x0045_1684, 0);
        c.bus.write32(0x0045_27d0, 0);
        c.bus.write32(0x0045_3180, 0);
        for &off in PRINTF_OFFS {
            c.bus.write32(0x0049_0000 + off, 0);
        }
    }

    /// Printf formats the libcdvd debug prints use (base `0x490000`); NULled
    /// so the real `scePrintf` returns at once on the debug legs.
    pub(crate) const PRINTF_OFFS: &[u32] = &[
        0x7a08, 0x7a28, 0x7a40, 0x7a50, 0x7a60, 0x7a78, 0x7aa0, 0x7ab8, 0x7ac8, 0x7ad8, 0x7b00,
        0x7b18, 0x7b38, 0x7b48, 0x7b60, 0x7b80, 0x7b98, 0x7bb0, 0x7bc8, 0x79e0,
    ];

    /// Gate block of [`fake_delay_thread`] (in the machine's RAM, so only the
    /// fixtures that set it see the fake).
    const DELAY_GATE: u32 = DATA + 0x6120;
    const DELAY_MAGIC: u32 = 0x444c_4159;
    /// Delays left before the drive goes idle.
    const DELAY_LEFT: u32 = DATA + 0x6124;

    /// `libcdvd_DelayThread` with its gate set: a fixed 20-cycle delay instead
    /// of the alarm and semaphore (the real one blocks the thread), and once
    /// the countdown runs out the drive is idle: no pending callback and no
    /// N- or S-command RPC in flight.
    fn fake_delay_thread(c: &mut Cpu) {
        if c.bus.read32(DELAY_GATE) != DELAY_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_delay_thread),
                ee::s15::f_00400838__generated,
            );
        }
        let left = c.bus.read32(DELAY_LEFT).saturating_sub(1);
        c.bus.write32(DELAY_LEFT, left);
        if left == 0 {
            c.bus.write32(0x0045_1634, 0);
            c.bus.write32(0x0045_27d0, 0);
            c.bus.write32(0x0045_3180, 0);
        }
        c.g[V0][0] = 0;
        c.cycles += 20;
        crate::abi::ret(c);
    }

    /// Gate block of [`fake_wait_sema`].
    const WAIT_GATE: u32 = DATA + 0x6100;
    const WAIT_MAGIC: u32 = 0x5250_4c59;
    /// Waits that come back before the server has answered.
    const WAIT_SILENT: u32 = DATA + 0x6104;
    /// Where the answer goes (a client's server word) and its value.
    const WAIT_REPLY_AT: u32 = DATA + 0x6108;
    const WAIT_REPLY: u32 = DATA + 0x610c;
    /// One shot: the next event this many cycles after the wait returns.
    const WAIT_ARM: u32 = DATA + 0x6110;

    /// `WaitSema` with its gate set: the RPC's semaphore is already signalled
    /// (the server answered at once), so the wait returns its id without
    /// blocking. After the silent waits it also writes the server's answer
    /// (the bound server word), and it can arm the next event. Hooked into
    /// `WaitSema`'s override slot through `fakes::hook`, gated on `WAIT_GATE`.
    fn fake_wait_sema(c: &mut Cpu) {
        if c.bus.read32(WAIT_GATE) != WAIT_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_wait_sema),
                ee::s15::f_00423de0__generated,
            );
        }
        c.cycles += 4;
        let silent = c.bus.read32(WAIT_SILENT);
        if silent > 0 {
            c.bus.write32(WAIT_SILENT, silent - 1);
        } else {
            let at = c.bus.read32(WAIT_REPLY_AT);
            if at != 0 {
                let reply = c.bus.read32(WAIT_REPLY);
                c.bus.write32(at, reply);
            }
        }
        let arm = c.bus.read32(WAIT_ARM);
        if arm != 0 {
            c.next_event = c.cycles + arm as u64;
            c.bus.write32(WAIT_ARM, 0);
        }
        c.g[V0][0] = sx(c.g[A0][0] as u32);
        crate::abi::ret(c);
    }

    /// Hooks the two fakes into their override slots (once per process).
    fn hook_drive_fakes() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00400838),
            fake_delay_thread,
            crate::difftest::fakes::prev_cell(fake_delay_thread),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00423DE0),
            fake_wait_sema,
            crate::difftest::fakes::prev_cell(fake_wait_sema),
        );
    }

    /// The SIF RPC packet pool the answered-RPC fixtures use.
    const RPC_PACKETS: u32 = DATA + 0x7040;

    /// Binds and calls that the server answers: the RPC library already set
    /// up, four free packets, commands sent to plain IOP memory (no reply
    /// packet ever comes back), and the fake `WaitSema` returning at once and,
    /// after `silent` waits, writing `client`'s server word.
    pub(crate) fn rpc_answered(c: &mut Cpu, client: u32, silent: u32) {
        hook_drive_fakes();
        c.bus.write32(0x0045_5180, 1); // sceSifInitRpc already ran
        c.bus.write32(0x0052_d680, 0x11); // request id counter
        c.bus.write32(0x0052_d684, RPC_PACKETS);
        c.bus.write32(0x0052_d688, 4);
        // Flag word (+0x10) bit 0 clear: every packet free.
        for i in 0..0x40 {
            c.bus.write32(RPC_PACKETS + i * 4, 0x5a5a_5a5a);
        }
        c.bus.write32(0x0052_bce0, 0x0001_f000); // IOP command buffer: plain IOP RAM
        c.bus.write32(client + 0x14, 0x0001_f400); // server's receive buffer
        c.bus.write32(WAIT_GATE, WAIT_MAGIC);
        c.bus.write32(WAIT_SILENT, silent);
        c.bus.write32(WAIT_REPLY_AT, client + 0x24);
        c.bus.write32(WAIT_REPLY, 0x0001_d2c4);
        c.bus.write32(WAIT_ARM, 0);
    }

    driven!(sce_cd_sync_gen_driven, ee::s15::f_004013e8__generated);

    driven!(sce_cd_sync_s_gen_driven, ee::s15::f_00401488__generated);

    driven!(sce_cd_init_gen_driven, ee::s15::f_00401718__generated);

    driven!(sce_cd_get_toc_gen_driven, ee::s15::f_00401fd8__generated);

    driven!(gen_sce_cd_get_disk_type, ee::s15::f_00402268__generated);

    driven!(gen_sce_cd_get_error, ee::s15::f_00402300__generated);

    driven!(gen_sce_cd_mmode, ee::s15::f_00402450__generated);

    driven!(gen_sce_cd_power_off, ee::s15::f_00402398__generated);

    driven!(gen_sce_cd_tray_req, ee::s15::f_00402618__generated);

    driven!(gen_libcdvd_ncmd_disk_ready, ee::s15::f_00401350__generated);

    driven!(gen_sce_cd_read_clock, ee::s15::f_00402520__generated);

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::FAKE;

    pub(crate) use crate::game::lib::eafile::tests::oc697_open;

    // -------------------------------------------------------------------
    // libcdvd_CallbackThread

    /// `libcdvd_CallbackThread`: the thread loops forever, so each seed picks
    /// the call at which a fake unwinds. The request word is -1 (exit), 0 or
    /// a command; debug printing on or off; a callback registered or not.
    #[test]
    fn libcdvd_callback_thread_matches() {
        covered(
            ee::s15::f_004009a8__generated,
            libcdvd_callback_thread,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0040_09a8, 0);
                oc697_open(c, 1 + seed % 9);
                elf_image(c);
                c.pc = 0x0040_09a8;
                c.bus.write32(0x0045_1620, r.next_u32());
                c.bus
                    .write32(0x0045_1658, [0xffff_ffff, 0, 5][(seed % 3) as usize]);
                c.bus.write32(0x0045_165c, r.next_u32());
                c.bus.write32(0x0045_1610, (seed / 3) % 2);
                c.bus
                    .write32(0x0052_64c0, if seed / 6 % 2 == 0 { 0 } else { FAKE + 0x40 });
                c.bus.write32(0x0052_64c4, r.next_u32());
                c.bus.write32(0x0045_1634, r.next_u32());
                c.bus.write32(0x0045_1614, r.next_u32());
                c.bus.write32(0x0052_64d4, r.next_u32());
                // `scePrintf` gets an empty format.
                c.bus.write8(0x0049_79e0, 0);
            },
        );
    }
}

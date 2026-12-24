//! `src/lib/eafile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // `EAMutex_Lock`/`Unlock` (0x3e5700/0x3e5760), under the names the
    // other EA units import from here.
}

// ---------------------------------------------------------------------------
// EAFile_ReleaseRequest: a release path chosen from flags in the request and
// the request-state table at `.rodata 0x495d40`.

// ---------------------------------------------------------------------------
// EAFile_StrICmp (0x3e2490, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// EAFile_AllocRequest (0x3de670)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// EAFile_QueueRead.

// ---------------------------------------------------------------------------
// 0x003de800 EAFile_AllocFileHandle

// ---------------------------------------------------------------------------
// EAFile_QueueOpen (0x3dd4e8)

// ---------------------------------------------------------------------------
// EAFile_QueueClose (0x3dd5a0)

// ---------------------------------------------------------------------------
// EAFile_FreeFileHandle (0x3de8c0)

// ---------------------------------------------------------------------------
// EAFile_ServiceQueue
// ---------------------------------------------------------------------------

/// Native resume of `ea_file_startup` (converted from the `entries` body): any entry
/// other than 0x003dcbd8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// File device (EAFile platform layer).
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // -------------------------------------------------- EAFile_ReleaseRequest

    use crate::difftest::fakes::machine;

    // -- 0x003de800 EAFile_AllocFileHandle -----------------------------------

    // ------------------------------------------------------ EAFile_QueueOpen

    // --------------------------------------------------- EAFile_FreeFileHandle

    use crate::difftest::put_words;

    use crate::difftest::fakes;

    thread_local! {
        /// Entry `pc`s of the hand-written side (`ea_counted!`), so a
        /// dispatcher test can assert the hand port itself resumed at each
        /// loop head (`check_events` only prints both sides' resumes pooled).
        static EAF_ENTRIES: std::cell::RefCell<std::collections::BTreeMap<u32, u32>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    /// Debug aid for finding `check_paths` totals: panics with each
    /// (label, total) the generated side takes, its seed count and first
    /// seed. `label` names the arm from the final machine (`None`: the
    /// faked call targets and V0).
    #[allow(dead_code)]
    pub(crate) fn ea_probe_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
        label: Option<&dyn Fn(&mut Cpu) -> String>,
    ) {
        let mut seen: std::collections::BTreeMap<(String, u64), (u32, u32)> =
            std::collections::BTreeMap::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            let name = match label {
                Some(f) => f(&mut c),
                None => {
                    let n = c.bus.read32(fakes::LOG_COUNT);
                    let calls: Vec<u32> = (0..n.min(12))
                        .map(|i| c.bus.read32(fakes::LOG_START + 0x220 * i))
                        .collect();
                    format!("calls={calls:x?} v0={:x}", c.g[V0][0])
                }
            };
            let e = seen.entry((name, c.cycles - before)).or_insert((0, seed));
            e.0 += 1;
        }
        let lines: Vec<String> = seen
            .iter()
            .map(|((l, k), (n, s))| format!("{k}: n={n} seed={s} {l}"))
            .collect();
        panic!("probe paths:\n{}", lines.join("\n"));
    }

    // -------------------------------------------------------------------
    // Leaf and simple functions.

    // -------------------------------------------------------------------
    // Gated slot fakes for the library calls of the CD functions.

    // -------------------------------------------------------------------
    // EAFile_CdReset

    // -------------------------------------------------------------------
    // EAFile_CdScanDir

    // -------------------------------------------------------------------
    // EAFile_CdReadThread

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::SP as STACK_TOP;

    /// Gate word of this module's fakes (in the machine's RAM) and its magic.
    pub(crate) const OC813_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC813_MAGIC: u32 = 0x4f43_3831;

    /// Fixture words the fakes read (steering the paths of the callers).
    pub(crate) const OC813_W: u32 = DATA + 0x20_0100;

    pub(crate) const OC813_INIT_RES: u32 = OC813_W;

    pub(crate) const OC813_DISK_VALS: u32 = OC813_W + 0x4;

    pub(crate) const OC813_DISK_CNT: u32 = OC813_W + 0xc;

    pub(crate) const OC813_STRLEN_VAL: u32 = OC813_W + 0x10;

    pub(crate) const OC813_CDRESET_VAL: u32 = OC813_W + 0x14;

    pub(crate) const OC813_STRNCMP_MISS: u32 = OC813_W + 0x18;

    pub(crate) const OC813_STRNCMP_CNT: u32 = OC813_W + 0x1c;

    pub(crate) const OC813_DINTR_VAL: u32 = OC813_W + 0x20;

    pub(crate) const OC813_BIND_RES: u32 = OC813_W + 0x24;

    pub(crate) const OC813_CALL_RES: u32 = OC813_W + 0x28;

    pub(crate) const OC813_BIND_LEFT: u32 = OC813_W + 0x2c;

    pub(crate) const OC813_STR_EMPTY: u32 = DATA + 0x20_0800;

    pub(crate) const OC813_STR_NAME: u32 = DATA + 0x20_0810;

    pub(crate) const OC813_LIST: u32 = DATA + 0x20_0900;

    pub(crate) const OC813_CD_BUF: u32 = DATA + 0x20_0400;

    /// Region of the "disc directory records" (below the scan limit 0x51a480).
    pub(crate) const OC813_RECORDS: u32 = 0x0051_a000;

    pub(crate) fn oc813_nop(_c: &mut Cpu, _a0: u32) {}

    /// A gated fake: with the gate set it logs the call like `fakes::fake`
    /// and then applies `post` (a forced result); with it off, the body that
    /// was in the slot runs.
    macro_rules! oc813_fake {
        ($name:ident, $generated:path, $target:expr, $post:expr) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC813_GATE) != OC813_MAGIC {
                    return crate::difftest::fakes::fall_back(c, prev_cell($name), $generated);
                }
                let a0 = c.g[A0][0] as u32;
                let ra = c.g[RA][0] as u32;
                fake(c, $target, ra);
                if c.pc == ra {
                    let post: fn(&mut Cpu, u32) = $post;
                    post(c, a0);
                }
            }
        };
    }

    pub(crate) fn oc813_post_cd_init(c: &mut Cpu, _a0: u32) {
        if c.bus.read32(OC813_INIT_RES) == 0 {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) fn oc813_post_disk_type(c: &mut Cpu, _a0: u32) {
        let n = c.bus.read32(OC813_DISK_CNT);
        c.bus.write32(OC813_DISK_CNT, n + 1);
        c.g[V0][0] = c.bus.read32(OC813_DISK_VALS + 4 * n.min(1)) as u64;
    }

    pub(crate) fn oc813_post_strlen(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_STRLEN_VAL) as u64;
    }

    pub(crate) fn oc813_post_strncmp(c: &mut Cpu, _a0: u32) {
        let n = c.bus.read32(OC813_STRNCMP_CNT);
        c.bus.write32(OC813_STRNCMP_CNT, n + 1);
        c.g[V0][0] = (n < c.bus.read32(OC813_STRNCMP_MISS)) as u64;
    }

    pub(crate) fn oc813_post_cd_reset(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_CDRESET_VAL) as u64;
    }

    pub(crate) fn oc813_post_dintr(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_DINTR_VAL) as u64;
    }

    /// `sceSifBindRpc`: the client's server word (`+0x24`) stays 0 for
    /// `OC813_BIND_LEFT` attempts, then becomes non-zero.
    pub(crate) fn oc813_post_bind(c: &mut Cpu, a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_BIND_RES) as i32 as i64 as u64;
        let left = c.bus.read32(OC813_BIND_LEFT);
        if left > 0 {
            c.bus.write32(OC813_BIND_LEFT, left - 1);
            c.bus.write32(a0.wrapping_add(0x24), 0);
        } else {
            c.bus.write32(a0.wrapping_add(0x24), 1);
        }
    }

    pub(crate) fn oc813_post_call_rpc(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_CALL_RES) as i32 as i64 as u64;
    }

    oc813_fake!(
        oc813_f_cd_init,
        ee::s15::f_00401718__generated,
        0x0040_1718,
        oc813_post_cd_init
    );

    oc813_fake!(
        oc813_f_cd_mmode,
        ee::s15::f_00402450__generated,
        0x0040_2450,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_disk_ready,
        ee::s15::f_00401bf0__generated,
        0x0040_1bf0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_disk_type,
        ee::s15::f_00402268__generated,
        0x0040_2268,
        oc813_post_disk_type
    );

    oc813_fake!(
        oc813_f_get_toc,
        ee::s15::f_00401fd8__generated,
        0x0040_1fd8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_flush,
        ee::s15::f_00424020__generated,
        0x0042_4020,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strcpy,
        ee::s15::f_004166f4__generated,
        0x0041_66f4,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strlen,
        ee::s15::f_00416810__generated,
        0x0041_6810,
        oc813_post_strlen
    );

    oc813_fake!(
        oc813_f_strcat,
        ee::s15::f_004162d0__generated,
        0x0041_62d0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strncmp,
        ee::s15::f_00416b18__generated,
        0x0041_6b18,
        oc813_post_strncmp
    );

    oc813_fake!(
        oc813_f_mem_zero,
        ee::s14::f_003e6220__generated,
        0x003e_6220,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_mem_set,
        ee::s14::f_003e6448__generated,
        0x003e_6448,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_reset,
        ee::s14::f_003e3618__generated,
        0x003e_3618,
        oc813_post_cd_reset
    );

    oc813_fake!(
        oc813_f_scan_dir,
        ee::s14::f_003e3758__generated,
        0x003e_3758,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_hash,
        ee::s14::f_003e39a8__generated,
        0x003e_39a8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_start_thread,
        ee::s15::f_00423bc0__generated,
        0x0042_3bc0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_ee_cb,
        ee::s15::f_00400a78__generated,
        0x0040_0a78,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_callback,
        ee::s15::f_004008a0__generated,
        0x0040_08a0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_add_callback,
        ee::s14::f_003e57f8__generated,
        0x003e_57f8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_dintr,
        ee::s15::f_0042c078__generated,
        0x0042_c078,
        oc813_post_dintr
    );

    oc813_fake!(
        oc813_f_eintr,
        ee::s15::f_0042c0c0__generated,
        0x0042_c0c0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_add_cmd,
        ee::s15::f_00426020__generated,
        0x0042_6020,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_bind,
        ee::s15::f_00426b48__generated,
        0x0042_6b48,
        oc813_post_bind
    );

    oc813_fake!(
        oc813_f_fd_sema,
        ee::s15::f_00427438__generated,
        0x0042_7438,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_wait_sema,
        ee::s15::f_00423de0__generated,
        0x0042_3de0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_signal_sema,
        ee::s15::f_00423dc0__generated,
        0x0042_3dc0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_call_rpc,
        ee::s15::f_00426d18__generated,
        0x0042_6d18,
        oc813_post_call_rpc
    );

    macro_rules! oc813_hook {
        ($slot:path, $fake:ident) => {
            hook(std::ptr::addr_of_mut!($slot), $fake, prev_cell($fake));
        };
    }

    /// Put every fake of this module in its override slot (once per process;
    /// they do nothing while the gate is off).
    pub(crate) fn oc813_hook_all() {
        oc813_hook!(ee::s15::OVERRIDE_00401718, oc813_f_cd_init);
        oc813_hook!(ee::s15::OVERRIDE_00402450, oc813_f_cd_mmode);
        oc813_hook!(ee::s15::OVERRIDE_00401BF0, oc813_f_disk_ready);
        oc813_hook!(ee::s15::OVERRIDE_00402268, oc813_f_disk_type);
        oc813_hook!(ee::s15::OVERRIDE_00401FD8, oc813_f_get_toc);
        oc813_hook!(ee::s15::OVERRIDE_00424020, oc813_f_flush);
        oc813_hook!(ee::s15::OVERRIDE_004166F4, oc813_f_strcpy);
        oc813_hook!(ee::s15::OVERRIDE_00416810, oc813_f_strlen);
        oc813_hook!(ee::s15::OVERRIDE_004162D0, oc813_f_strcat);
        oc813_hook!(ee::s15::OVERRIDE_00416B18, oc813_f_strncmp);
        oc813_hook!(ee::s14::OVERRIDE_003E6220, oc813_f_mem_zero);
        oc813_hook!(ee::s14::OVERRIDE_003E6448, oc813_f_mem_set);
        oc813_hook!(ee::s14::OVERRIDE_003E3618, oc813_f_cd_reset);
        oc813_hook!(ee::s14::OVERRIDE_003E3758, oc813_f_scan_dir);
        oc813_hook!(ee::s14::OVERRIDE_003E39A8, oc813_f_hash);
        oc813_hook!(ee::s15::OVERRIDE_00423BC0, oc813_f_start_thread);
        oc813_hook!(ee::s15::OVERRIDE_00400A78, oc813_f_cd_ee_cb);
        oc813_hook!(ee::s15::OVERRIDE_004008A0, oc813_f_cd_callback);
        oc813_hook!(ee::s14::OVERRIDE_003E57F8, oc813_f_add_callback);
        oc813_hook!(ee::s15::OVERRIDE_0042C078, oc813_f_dintr);
        oc813_hook!(ee::s15::OVERRIDE_0042C0C0, oc813_f_eintr);
        oc813_hook!(ee::s15::OVERRIDE_00426020, oc813_f_add_cmd);
        oc813_hook!(ee::s15::OVERRIDE_00426B48, oc813_f_bind);
        oc813_hook!(ee::s15::OVERRIDE_00427438, oc813_f_fd_sema);
        oc813_hook!(ee::s15::OVERRIDE_00423DE0, oc813_f_wait_sema);
        oc813_hook!(ee::s15::OVERRIDE_00423DC0, oc813_f_signal_sema);
        oc813_hook!(ee::s15::OVERRIDE_00426D18, oc813_f_call_rpc);
    }

    pub(crate) const OC813_SEEDS: u32 = 240;

    /// `EAFile_CdInit(max_files, table)`: boots the CD driver (`sceCdInit`,
    /// disc type 0x12 or 0x14), reads the disc directory list (or the ISO
    /// root records), builds the file table and starts the CD callbacks.
    /// The fixture steers each stage: `sceCdInit` result, the two
    /// `sceCdGetDiskType` answers, the directory list (none, empty, 1-2
    /// entries, with a `\` path), the root record scan (hit after 0, 2 or
    /// never) and the entry count against `max_files`.
    pub(crate) fn oc813_cd_init_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 813_001, 34);
        oc813_hook_all();
        c.bus.write32(OC813_GATE, OC813_MAGIC);
        c.pc = 0x003e_4040;
        c.g[A0][0] = (seed % 4) as u64;
        c.bus.write32(OC813_INIT_RES, (seed % 13 != 0) as u32);
        let disk: [u32; 2] = match seed % 7 {
            1 | 4 => [0x13, 0x14],
            2 => [0x13, 0x15],
            5 => [0x14, 0x14],
            _ => [0x12, 0],
        };
        put_words(c, OC813_DISK_VALS, &disk);
        c.bus.write32(OC813_STRLEN_VAL, 4 + seed % 3);
        let cdreset = if (seed / 2) % 2 == 0 {
            OC813_RECORDS
        } else {
            OC813_CD_BUF
        };
        c.bus.write32(OC813_CDRESET_VAL, cdreset);
        c.bus
            .write32(OC813_STRNCMP_MISS, [0, 2, 40][((seed / 7) % 3) as usize]);
        // Disc root records: length 0x40, name length 3.
        for i in 0..24 {
            let rec = OC813_RECORDS + 0x40 * i;
            c.bus.write32(rec, 0x40);
            c.bus.write32(rec + 0x20, 3);
        }
        c.bus.write32(OC813_CD_BUF, 0x40);
        // Globals of the file system (0x450c10 table, 0x450c58 config).
        c.bus.write32(0x0045_0c14, FAKE + 0x10);
        c.bus.write32(0x0045_0c18, FAKE + 0x20);
        c.bus.write32(0x0045_0c5c, 4 * (seed % 3));
        c.bus.write32(0x0045_0c6c, (seed / 11) % 3);
        c.bus.write32(
            0x0045_0c58,
            if (seed / 5) % 2 == 0 {
                OC813_STR_EMPTY
            } else {
                OC813_STR_NAME
            },
        );
        c.bus.write32(OC813_STR_NAME, 0x0043_4241);
        let kind = (seed / 3) % 4;
        if kind == 0 {
            c.bus.write32(0x0045_0c30, 0);
        } else {
            c.bus.write32(0x0045_0c30, OC813_LIST);
            let n = kind - 1;
            for i in 0..n {
                put_words(
                    c,
                    OC813_LIST + 16 * i,
                    &[
                        OC813_STR_NAME,
                        seed.wrapping_mul(7) + i,
                        0x1000 + i,
                        0x20 + i,
                    ],
                );
            }
            c.bus.write32(OC813_LIST + 16 * n, OC813_STR_EMPTY);
        }
        // The path string strcpy would have left (fake: not written), with
        // backslashes for the conversion loop.
        if seed % 2 == 0 {
            put_words(c, STACK_TOP - 0x1c0, &[0x0062_5c61, 0]);
        }
    }

    // -------------------------------------------------------------------
    // EAFile_CdInit

    // -------------------------------------------------------------------
    // EAFile_CdMountDisc

    // -------------------------------------------------------------------
    // EAFile_CdIssueRead

    // -------------------------------------------------------------------
    // EAFile_CdShutdown

    // -------------------------------------------------------------------
    // EAFile_HostWriteFileChecked / EAFile_HostWriteFile

    // -------------------------------------------------------------------
    // EAFile_Shutdown
}

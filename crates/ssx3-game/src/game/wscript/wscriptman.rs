//! `src/wscript/wscriptman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::sound::bankmonitor::p;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------- wscript list

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// WScriptMan_HasObjScript1.

// ---------------------------------------------------------------------------
// WScript collect-set lookups (single-entry tables).

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// Replay.

/// `lw_4` (sign-extended).
#[inline(always)]
pub(crate) fn lw_4(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// ---------------------------------------------------------------------------
// WScript process manager.

// ---------------------------------------------------------------------------
// `WScriptMan_CreateMission` (0x309568): allocate and construct a mission
// script, push it on the front or back process list, and return it.

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// WScriptMan_GetHudTargetHeight (0x0000309ba8).

// ---------------------------------------------------------------------------
// WScriptMan_CollectItem (0x000030b9a0).

// ---------------------------------------------------------------------------
// WScriptMan_CallFunc (0x309c88, wscriptman.cpp)

// ---------------------------------------------------------------------------
// WScriptMan_FocusLeave (0x30a460, wscriptman.cpp)

// ---------------------------------------------------------------------------
// WScriptMan_OnObjectTrigger (0x30a060)

// ---------------------------------------------------------------------------
// WScriptMan_FocusEnter (0x30a3a0)

pub(crate) mod wsm_save {}

// ---------------------------------------------------------------------------
// WScriptMan_SaveProcessList (0x30bc80)

// ---------------------------------------------------------------------------
// 0x0030a298 WScriptMan_RunObjScript1

// ---------------------------------------------------------------------------
// WScriptProcessList_Count (0x30b228)

// ---------------------------------------------------------------------------
// WScriptMan_PostAirEvent (0x3098b0)

// ---------------------------------------------------------------------------
// WScriptMan_CollectSetSave (0x30c6c8)

// ---------------------------------------------------------------------------
// WScriptMan_RunKillScript (0x30a5c0)

// ---------------------------------------------------------------------------
// WScriptMan_MissionCommand
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ------------------------------------------------------- destructors (batch)

    // -----------------------------------------------------------------------
    // 0x309750 WScriptMan_StartProcess / 0x309798 WScriptMan_StopProcess.

    // ------------------------------------------------------------------
    // WScript.

    // ------------------------------------------------------------- replay

    // ----------------------------------------------------- script and riders

    // ------------------------------------------------------ WScript manager

    use crate::difftest::fakes::{self};

    // ------------------------------------------------ WScriptMan_OnObjectTrigger

    // --------------------------------------- WScriptMan_CollectSetSave

    // -- 0x30a5c0 WScriptMan_RunKillScript ---------------------------------

    pub(crate) use crate::game::main::ssxapp::ssx_load_net_modules;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_gp;

    pub(crate) use crate::game::main::ssxapp::tests::oc429_w;

    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;

    macro_rules! oc429_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC429_CTRL) != OC429_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc429_fake_call(c, $addr, ra);
                }
            )*

        };
    }

    oc429_fakes! {}

    /// Set in the child process of the tests that need an empty function
    /// table (every callee then lands in the logging fake).
    pub(crate) const OC429_CHILD_ENV: &str = "SSX3_OC429_CHILD";

    /// Result queue of the module-loader stub: `[head, len, values: u64 ...]`.
    pub(crate) const OC429_LOAD_Q: u32 = DATA + 0x20_1000;

    /// `0x319718` (the IOP module loader): logs the call, then returns the
    /// next queued result (negative = load failed).
    pub(crate) fn oc429_stub_load(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_9718, ret);
        if c.pc != ret {
            return;
        }
        let head = c.bus.read32(OC429_LOAD_Q);
        if head < c.bus.read32(OC429_LOAD_Q + 4) {
            c.bus.write32(OC429_LOAD_Q, head + 1);
            c.g[V0][0] = c.bus.read64(OC429_LOAD_Q + 8 + 8 * head);
        }
    }

    pub(crate) static OC429_STUBS: [FnEntry; 1] = [FnEntry {
        start: 0x0031_9718,
        end: 0x0031_971c,
        f: oc429_stub_load,
    }];

    /// Run test `name` of this module in a child process (the same test
    /// binary, `--exact`) where `body` runs against the stub function table:
    /// a table swap in the shared test process would race with the other
    /// tests' `fresh()`.
    pub(crate) fn oc429_in_child(name: &str, body: fn()) {
        if std::env::var_os(OC429_CHILD_ENV).is_some() {
            return body();
        }
        let path = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([path.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC429_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child failed:\n{text}"
        );
    }

    /// Queue `n` loader results, each failing (-1) with the given chance.
    pub(crate) fn oc429_load_results(c: &mut Cpu, r: &mut Rng, n: u32) {
        c.bus.write32(OC429_LOAD_Q, 0);
        c.bus.write32(OC429_LOAD_Q + 4, n);
        for i in 0..n {
            let v: u64 = if r.next_u32() % 3 == 0 { u64::MAX } else { 5 };
            c.bus.write64(OC429_LOAD_Q + 8 + 8 * i, v);
        }
    }

    pub(crate) fn oc429_lnm_checked() {
        covered(
            ee::s05::f_00228ee0__generated,
            ssx_load_net_modules,
            100,
            &|c, seed| {
                register_functions(&OC429_STUBS);
                let mut r = machine(c, seed, 0x228ee0, 30);
                c.pc = 0x0022_8ee0;
                oc429_w(c, oc429_gp(0xda4), r.next_u32());
                oc429_load_results(c, &mut r, 20);
            },
        );
    }

    /// `ssx_LoadNetModules`: every combination of failing SMAP / SPDUART
    /// loads (PPPOE, the voice modules and their start/stop), unwinds in any
    /// of the ~25 calls. Runs in a child process whose function table holds
    /// only the loader stub (all other callees are unported).
    #[test]
    fn ssx_load_net_modules_matches() {
        oc429_in_child("ssx_load_net_modules_matches", oc429_lnm_checked);
    }
}

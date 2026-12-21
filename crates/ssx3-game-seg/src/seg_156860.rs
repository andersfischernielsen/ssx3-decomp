//! `seg_156860` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_156860-1`): the comm-system version-tag getter and channel query, the
//! DNAS-manager constructor, and the comm-system connection-handshake update.
//!
//! The comm object (`cCommSystem`) and the DNAS manager stay in guest RAM at their real
//! layouts, reached through the named offsets below. `cCommSystem_Update`'s state table
//! (`0x0048_0330`) and its connection state fields stay in guest RAM as well. Calls into code
//! that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes, so the call logs match the generated bodies'.
//!
//! Held out of `TYPED` under Rule 4 (the old register-level body stays in `ssx3-game`; the typed
//! body and boundary test live in `held`/`tests` for the record):
//! - `cCommSystem_Update` (0x00255a20): in state 4 (`HANDLER_ADDRESS_WAIT`, 0x00255b5c..0x00255b74)
//!   it passes the frame's local address word (`frame+0`, `sp+0`) as `a1` to the register-level
//!   `cCommSystem_GetLocalAddr` (0x00256038) and reads it back after the call. Exact frontier:
//!   the callee-written 4-byte local address word at `frame+0..frame+3`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the held body's `0x50`-byte local-address frame and the ctor's call
//! frame), incidental `v0` leftovers of void functions, event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz fixtures never make an event due; the channel loop's
//! `S2 >= 0` back edge is also never taken after its single slot), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `DNASAuth_Init` (`0x00256228`) / `DNASMan_clear`.
const DNAAUTH_INIT: u32 = 0x0025_6228;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The version-tag string returned by `cCommSystem_GetVersionTag` (`0x0048_1370`).
const VERSION_TAG_ADDRESS: u32 = 0x0048_1370;

/// `cCommSystem` channel array stride (`self->channels[index]`).
const CHANNEL_SLOT_STRIDE: u32 = 4;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- cCommSystem_GetVersionTag (0x255a10). ----------------------------------------------------

/// `const char *cCommSystem_GetVersionTag(void)` (0x255a10): returns the version-tag string at
/// `0x0048_1370`.
pub fn c_comm_system_get_version_tag() -> u32 {
    VERSION_TAG_ADDRESS
}

fn a_c_comm_system_get_version_tag(c: &mut Cpu) {
    set_ret(c, c_comm_system_get_version_tag());
    ret(c);
}

// --- cCommSystem_HasChannel (0x255d38). --------------------------------------------------------

/// `bool cCommSystem_HasChannel(cCommSystem *self, int index)` (0x255d38): whether
/// `self->channels[index]` is a nonzero word.
pub fn c_comm_system_has_channel(c: &mut Cpu, comm: u32, index: u32) -> bool {
    c.lw(comm.wrapping_add(index.wrapping_mul(CHANNEL_SLOT_STRIDE))) != 0
}

fn a_c_comm_system_has_channel(c: &mut Cpu) {
    let comm = arg(c, 0);
    let index = arg(c, 1);
    let v = c_comm_system_has_channel(c, comm, index);
    set_ret(c, v as u32);
    ret(c);
}

// --- cFEStateAuthDNASCreate_ctor (0x2561b8). ---------------------------------------------------

/// `cFEStateAuthDNASCreate_ctor(cFEStateAuthDNASCreate *self)` (0x2561b8, `DNASMan_DNASMan`):
/// call `DNASAuth_Init(self)` with the whole incoming `a0` lane and return that whole lane.
pub fn cfe_state_auth_dnas_create_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(c, DNAAUTH_INIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cfe_state_auth_dnas_create_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_state_auth_dnas_create_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `cCommSystem_Update` (0x00255a20) is held out under Rule 4 (legacy `cCommSystem_GetLocalAddr`
/// writes the frame's local address word, read back by the caller; see the module docs); its old
/// body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_5a10,
        a_c_comm_system_get_version_tag,
        "cCommSystem_GetVersionTag",
    ),
    (
        0x0025_5d38,
        a_c_comm_system_has_channel,
        "cCommSystem_HasChannel",
    ),
    (
        0x0025_61b8,
        a_cfe_state_auth_dnas_create_ctor,
        "cFEStateAuthDNASCreate_ctor",
    ),
];

// --- Held typed body (Rule 4; test-only for the record). ---------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::{call_full, R};
    use crate::abi::arg64;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::Cpu;

    // `cCommSystem_Update` entry and jump-out extent.
    pub(crate) const ENTRY: u32 = 0x0025_5a20;
    const END: u32 = 0x0025_5bf4;

    // `cCommSystem` fields and connection states.
    pub(crate) const CONFIG_INDEX: u32 = 0x1c;
    pub(crate) const STATE: u32 = 0x20;
    pub(crate) const CONNECT_TIMER: u32 = 0x24;
    pub(crate) const BROADBAND: u32 = 0x2c;
    pub(crate) const CONNECTION_TYPE: u32 = 0x30;
    const STATE_COUNT: u64 = 7;
    pub(crate) const STATE_CONNECTING: u64 = 3;
    pub(crate) const STATE_ADDRESS_WAIT: u64 = 4;
    pub(crate) const STATE_CONNECTED: u64 = 5;
    /// Ticks of connect timeout from link-up to a local address (`0x708`).
    pub(crate) const ADDRESS_WAIT_TICKS: u32 = 0x708;

    /// Handler address for each state, in `.rodata` (`0x0048_0330`).
    pub(crate) const STATE_TABLE: u32 = 0x0048_0330;
    pub(crate) const HANDLER_REQUEST_CONNECT: u32 = 0x0025_5a64;
    pub(crate) const HANDLER_CONNECTING: u32 = 0x0025_5aa8;
    pub(crate) const HANDLER_ADDRESS_WAIT: u32 = 0x0025_5b5c;
    pub(crate) const HANDLER_CONNECTED: u32 = 0x0025_5b80;
    pub(crate) const HANDLER_IDLE: u32 = 0x0025_5bb4;

    /// Connection settings table, indexed by [`CONFIG_INDEX`] (`stride 0x100`).
    pub(crate) const NET_CONFIGS: u32 = 0x0053_6810;
    const CONFIG_SHIFT: u32 = 8;

    /// `NetConnStatus` selectors and timeout error word.
    pub(crate) const STATUS_ONLINE: u32 = u32::from_be_bytes(*b"onln");
    pub(crate) const STATUS_HOST: u32 = u32::from_be_bytes(*b"host");
    pub(crate) const STATUS_TYPE: u32 = u32::from_be_bytes(*b"type");
    pub(crate) const STATUS_BROADBAND: u32 = u32::from_be_bytes(*b"bbnd");
    pub(crate) const STATUS_CONNECT: u32 = u32::from_be_bytes(*b"conn");
    pub(crate) const ERROR_PREFIX: u32 = b'-' as u32;
    pub(crate) const ERROR_TIMEOUT: u32 = u32::from_be_bytes(*b"time");

    /// Channel vtable field and update slot.
    pub(crate) const CHANNEL_VTABLE: u32 = 8;
    pub(crate) const UPDATE_DELTA: u32 = 0x18;
    pub(crate) const UPDATE_METHOD: u32 = 0x1c;

    /// Guest callees still called by address.
    pub(crate) const NET_CONN_IDLE: u32 = 0x003f_42a0;
    pub(crate) const NET_CONN_STATUS: u32 = 0x003f_3cc0;
    pub(crate) const NET_CONN_CONNECT: u32 = 0x003f_3c50;
    pub(crate) const C_COMM_SYSTEM_SET_ERROR: u32 = 0x0025_5fe8;
    pub(crate) const C_COMM_SYSTEM_GET_LOCAL_ADDR: u32 = 0x0025_6038;

    /// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion and
    /// left lowered when `f` unwinds (the old prologue/epilogue).
    fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let stack = c.g[SP][0];
        let base = (stack as u32).wrapping_sub(bytes);
        c.g[SP][0] = sx(base);
        let r = f(c, base);
        if r.is_ok() {
            c.g[SP][0] = stack;
        }
        r
    }

    /// `void cCommSystem_Update(cCommSystem *self)` (0x255a20): advance the connection
    /// handshake, discover the local address, service the one channel slot, and report an error
    /// when the connect timeout expires. `Ok(false)` is the old body's `jump_out` path.
    pub(crate) fn c_comm_system_update(c: &mut Cpu, self_full: u64) -> R<bool> {
        let comm = self_full as u32;
        call_full(c, NET_CONN_IDLE, [0; 8])?;
        let state = c.lw(comm.wrapping_add(STATE));
        if state < STATE_COUNT {
            let table_entry = STATE_TABLE.wrapping_add((state as u32).wrapping_shl(2));
            let handler = c.lw(table_entry) as u32;
            match handler {
                HANDLER_REQUEST_CONNECT => {
                    let online = call_full(
                        c,
                        NET_CONN_STATUS,
                        [STATUS_ONLINE as u64, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                    if online == 0 {
                        let index = c.lw(comm.wrapping_add(CONFIG_INDEX)) as u32;
                        let cfg = sx(index.wrapping_shl(CONFIG_SHIFT).wrapping_add(NET_CONFIGS));
                        call_full(c, NET_CONN_CONNECT, [cfg, 0, 0, 0, 0, 0, 0, 0])?;
                        c.sw(comm.wrapping_add(STATE), STATE_CONNECTING);
                    }
                }
                HANDLER_CONNECTING => {
                    let online = call_full(
                        c,
                        NET_CONN_STATUS,
                        [STATUS_ONLINE as u64, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                    if online != 0 {
                        let host = call_full(
                            c,
                            NET_CONN_STATUS,
                            [STATUS_HOST as u64, 0, 0, 0, 0, 0, 0, 0],
                        )?;
                        if host != 0 {
                            c.sw(comm.wrapping_add(CONNECT_TIMER), ADDRESS_WAIT_TICKS as u64);
                            c.sw(comm.wrapping_add(STATE), STATE_ADDRESS_WAIT);
                            let ty = call_full(
                                c,
                                NET_CONN_STATUS,
                                [STATUS_TYPE as u64, 0, 0, 0, 0, 0, 0, 0],
                            )?;
                            c.sw(comm.wrapping_add(CONNECTION_TYPE), ty);
                            let bb = call_full(
                                c,
                                NET_CONN_STATUS,
                                [STATUS_BROADBAND as u64, 0, 0, 0, 0, 0, 0, 0],
                            )?;
                            if bb == 1 {
                                c.sw(comm.wrapping_add(BROADBAND), bb);
                            }
                        }
                    }
                    let conn = call_full(
                        c,
                        NET_CONN_STATUS,
                        [STATUS_CONNECT as u64, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                    let top = ((conn as u32 as i32) >> 24) as u32;
                    if top == ERROR_PREFIX {
                        call_full(
                            c,
                            C_COMM_SYSTEM_SET_ERROR,
                            [self_full, conn, 0, 0, 0, 0, 0, 0],
                        )?;
                        c.sw(comm.wrapping_add(CONNECT_TIMER), 0);
                    }
                }
                HANDLER_ADDRESS_WAIT => {
                    with_stack(c, 0x50, |c, frame| {
                        call_full(
                            c,
                            C_COMM_SYSTEM_GET_LOCAL_ADDR,
                            [self_full, sx(frame), 0, 0, 0, 0, 0, 0],
                        )?;
                        if c.lw(frame) != 0 {
                            c.sw(comm.wrapping_add(CONNECT_TIMER), 0);
                            c.sw(comm.wrapping_add(STATE), STATE_CONNECTED);
                        }
                        Ok(())
                    })?;
                }
                HANDLER_CONNECTED => {
                    let channel = c.lw(comm) as u32;
                    if channel != 0 {
                        let vt = c.lw(channel.wrapping_add(CHANNEL_VTABLE)) as u32;
                        let delta = c.lh(vt.wrapping_add(UPDATE_DELTA)) as u32;
                        let method = c.lw(vt.wrapping_add(UPDATE_METHOD)) as u32;
                        let this_full = sx(channel.wrapping_add(delta));
                        call_full(c, method, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
                    }
                }
                HANDLER_IDLE => {}
                _ => {
                    c.g[A0][0] = sx(handler);
                    c.g[V0][0] = sx(STATE_TABLE);
                    c.g[V1][0] = sx(table_entry);
                    c.jump_out(handler, ENTRY, END);
                    return Ok(false);
                }
            }
        }
        let timer = c.lw(comm.wrapping_add(CONNECT_TIMER));
        if (timer as i64) > 0 {
            let next = sx((timer as u32).wrapping_sub(1));
            c.sw(comm.wrapping_add(CONNECT_TIMER), next);
            if (next as i64) <= 0 {
                call_full(
                    c,
                    C_COMM_SYSTEM_SET_ERROR,
                    [self_full, ERROR_TIMEOUT as u64, 0, 0, 0, 0, 0, 0],
                )?;
                c.sw(comm.wrapping_add(CONNECT_TIMER), 0);
            }
        }
        Ok(true)
    }

    /// Adapter of the held `cCommSystem_Update` (Rule 4); used by the boundary test only.
    pub(crate) fn a_c_comm_system_update(c: &mut Cpu) {
        let ra = c.g[RA][0];
        match c_comm_system_update(c, arg64(c, 0)) {
            Ok(true) => {
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
            Ok(false) | Err(_) => {}
        }
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_156860`).
    const GATE: u32 = DATA + 0x4440;
    const MAGIC: u32 = 0x5e31_0002;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_UNWIND: u32 = F + 0x40;
    const CFG: u32 = F + 0x100;
    const CFG_UNWIND_TARGET: u32 = CFG;
    const CFG_UNWIND_SELECTOR: u32 = CFG + 4;
    const CFG_ONLINE: u32 = CFG + 8;
    const CFG_HOST: u32 = CFG + 16;
    const CFG_TYPE: u32 = CFG + 24;
    const CFG_BBND: u32 = CFG + 32;
    const CFG_CONN: u32 = CFG + 40;
    const CFG_LOCAL: u32 = CFG + 48;
    const JOURNAL: u32 = F + 0x300;
    const J_STATUS_A0: u32 = JOURNAL;
    const J_CONNECT_A0: u32 = JOURNAL + 8;
    const J_SET_ERROR_A0: u32 = JOURNAL + 16;
    const J_SET_ERROR_A1: u32 = JOURNAL + 24;
    const J_GET_LOCAL_A0: u32 = JOURNAL + 32;
    const J_GET_LOCAL_A1: u32 = JOURNAL + 40;
    const J_CTOR_A0: u32 = JOURNAL + 48;
    const SELF: u32 = F + 0x1000;
    const CHANNEL: u32 = F + 0x2000;
    const VTABLE: u32 = F + 0x2100;
    const HAS_REGION: u32 = F + 0x3000;
    const CTOR_SELF: u32 = F + 0x4000;

    const ENTRY_VERSION: u32 = 0x0025_5a10;
    const ENTRY_HAS_CHANNEL: u32 = 0x0025_5d38;
    const ENTRY_CTOR: u32 = 0x0025_61b8;
    const UNWOUND_PC: u32 = 0xdead_0000;

    const TIMERS: [u32; 7] = [0, 1, 2, 0x708, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
    const SCENARIOS: u32 = 40;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn maybe_unwind(c: &mut Cpu, target: u32) {
        if c.bus.read32(CFG_UNWIND_TARGET) == target {
            c.pc = UNWOUND_PC;
        }
    }

    fn fake_net_conn_idle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_idle),
                ssx3_ee::s14::f_003f42a0__generated,
            );
        }
        fakes::fake_call(c, NET_CONN_IDLE);
        maybe_unwind(c, NET_CONN_IDLE);
    }

    fn fake_net_conn_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_status),
                ssx3_ee::s14::f_003f3cc0__generated,
            );
        }
        let selector = c.g[A0][0] as u32;
        c.bus.write64(J_STATUS_A0, c.g[A0][0]);
        fakes::fake_call(c, NET_CONN_STATUS);
        let cfg = match selector {
            STATUS_ONLINE => CFG_ONLINE,
            STATUS_HOST => CFG_HOST,
            STATUS_TYPE => CFG_TYPE,
            STATUS_BROADBAND => CFG_BBND,
            STATUS_CONNECT => CFG_CONN,
            _ => 0,
        };
        let answer = if cfg == 0 { 0 } else { c.bus.read64(cfg) };
        c.g[V0][0] = answer;
        if c.bus.read32(CFG_UNWIND_TARGET) == NET_CONN_STATUS {
            let wanted = c.bus.read32(CFG_UNWIND_SELECTOR);
            if wanted == 0 || wanted == selector {
                c.pc = UNWOUND_PC;
            }
        }
    }

    fn fake_net_conn_connect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_connect),
                ssx3_ee::s14::f_003f3c50__generated,
            );
        }
        c.bus.write64(J_CONNECT_A0, c.g[A0][0]);
        fakes::fake_call(c, NET_CONN_CONNECT);
        maybe_unwind(c, NET_CONN_CONNECT);
    }

    fn fake_set_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_error),
                ssx3_ee::s06::f_00255fe8__generated,
            );
        }
        c.bus.write64(J_SET_ERROR_A0, c.g[A0][0]);
        c.bus.write64(J_SET_ERROR_A1, c.g[A1][0]);
        fakes::fake_call(c, C_COMM_SYSTEM_SET_ERROR);
        maybe_unwind(c, C_COMM_SYSTEM_SET_ERROR);
    }

    fn fake_get_local_addr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_local_addr),
                ssx3_ee::s06::f_00256038__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        c.bus.write64(J_GET_LOCAL_A0, c.g[A0][0]);
        c.bus.write64(J_GET_LOCAL_A1, c.g[A1][0]);
        fakes::fake_call(c, C_COMM_SYSTEM_GET_LOCAL_ADDR);
        if c.bus.read32(CFG_UNWIND_TARGET) == C_COMM_SYSTEM_GET_LOCAL_ADDR {
            c.pc = UNWOUND_PC;
            return;
        }
        let local = c.bus.read32(CFG_LOCAL);
        c.bus.write32(out, local);
    }

    fn fake_dnas_auth_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dnas_auth_init),
                ssx3_ee::s06::f_00256228__generated,
            );
        }
        c.bus.write64(J_CTOR_A0, c.g[A0][0]);
        fakes::fake_call(c, DNAAUTH_INIT);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = UNWOUND_PC;
        }
    }

    fn arm_update() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F42A0),
                fake_net_conn_idle,
                prev_cell(fake_net_conn_idle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3CC0),
                fake_net_conn_status,
                prev_cell(fake_net_conn_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3C50),
                fake_net_conn_connect,
                prev_cell(fake_net_conn_connect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255FE8),
                fake_set_error,
                prev_cell(fake_set_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256038),
                fake_get_local_addr,
                prev_cell(fake_get_local_addr),
            );
        });
    }

    fn arm_ctor() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256228),
                fake_dnas_auth_init,
                prev_cell(fake_dnas_auth_init),
            );
        });
    }

    // --- cCommSystem_GetVersionTag. ------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Straight line:
    // returns 0x00481370 sign-extended into the whole v0 lane; incoming arguments and RA high bits
    // ignored. v0 and return pc compared through RESULT/RESULT_PC.

    pair!(
        old_get_version_tag,
        new_get_version_tag,
        ssx3_ee::s06::f_00255a10__generated,
        a_c_comm_system_get_version_tag
    );

    #[test]
    fn c_comm_system_get_version_tag_boundary() {
        fakes::boundary_mapped(
            old_get_version_tag,
            new_get_version_tag,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_VERSION);
                c.g[RA][0] = if seed % 2 == 0 {
                    sx(0x0040_0000u32.wrapping_add(8 * seed))
                } else {
                    full64(&mut r)
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cCommSystem_HasChannel. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped). Reads one 32-bit word at self + (index << 2) with 32-bit
    // address arithmetic and high argument words ignored; index covers 0..4, 0x40000000/1 (shift
    // wrap) and 0xfffffffc (-16); words cover 0, 1, 0x80000000, 0x7fffffff, 0xffffffff and
    // random; result is 0/1 in whole v0, pc through RESULT/RESULT_PC.

    pair!(
        old_has_channel,
        new_has_channel,
        ssx3_ee::s06::f_00255d38__generated,
        a_c_comm_system_has_channel
    );

    #[test]
    fn c_comm_system_has_channel_boundary() {
        fakes::boundary_mapped(
            old_has_channel,
            new_has_channel,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_HAS_CHANNEL);
                fill(c, &mut r, HAS_REGION, 0x1000 / 4);
                let base = HAS_REGION + 0x800;
                let idx: u32 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0x4000_0000,
                    6 => 0x4000_0001,
                    _ => 0xffff_fffc,
                };
                let word = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(base.wrapping_add(idx.wrapping_shl(2)), word);
                c.g[A0][0] = high_bits(&mut r, seed) | base as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cFEStateAuthDNASCreate_ctor. ----------------------------------------------------------
    // Calls DNASAuth_Init once (gated fake journaling the whole incoming a0) and returns that
    // whole lane (high-word variants); the fake unwinds on seed % 6 == 0, exercising the early
    // return after the call with the callee's v0 (compared through RESULT/RESULT_PC). Incoming
    // a1..a3 are zero because the callee ignores them.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s06::f_002561b8__generated,
        a_cfe_state_auth_dnas_create_ctor
    );

    #[test]
    fn cfe_state_auth_dnas_create_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            arm_ctor();
            c.bus.write64(J_CTOR_A0, 0);
            c.bus.write32(CFG_UNWIND, (seed % 6 == 0) as u32);
            let ptr = CTOR_SELF + 0x40 * (seed % 4);
            fill(c, &mut r, CTOR_SELF, 0x100 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | ptr as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cCommSystem_Update, held under Rule 4. ------------------------------------------------
    // Reached: NetConnIdle; states 0/1/6 idle, 7/0x80000000/0xffffffff out of range; state 2
    // online nonzero (normal and high-only), offline connect with zero, positive and negative
    // config index; state 3 online offline/online host missing/ready (type store, broadband 1/0/
    // whole-64 non-1/0xffffffff), conn error top byte 0x2d (whole lane forwarded, including high
    // words) and non-error; state 4 local address zero/1/0x80000000; state 5 no channel and
    // channel vtable deltas 0, -8, 0x7ffc, i16::MIN; unknown handler table word targets
    // 0x00255c00, 0x80000000 and 0; timer values 0, 1, 2, 0x708, 0x7fffffff, 0x80000000,
    // 0xffffffff (decrement, expiry SetError 'time', nonpositive skip, sign-ext negative skip);
    // unwind after NetConnIdle, NetConnStatus (online in states 2 and 3, host, type, bbnd, conn),
    // NetConnConnect, SetError (state 3 error and timer expiry), and GetLocalAddr. Frontier:
    // the callee-written local address word at frame+0..frame+3 passed to legacy
    // cCommSystem_GetLocalAddr and read back (why held). Not reached: the channel update call's
    // unwind check (the synthetic vtable target does not unwind) and the channel loop's back
    // edge/event check (the single slot always decrements S2 to -1 before the branch).

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s06::f_00255a20__generated,
        a_c_comm_system_update
    );

    #[test]
    fn c_comm_system_update_held_boundary() {
        let seeds = SCENARIOS * TIMERS.len() as u32;
        fakes::boundary(old_update, new_update, seeds, &|c, seed| {
            let scenario = seed % SCENARIOS;
            let timer = TIMERS[((seed / SCENARIOS) as usize) % TIMERS.len()];
            let mut r = prepare(c, seed, ENTRY);
            arm_update();
            for i in 0..16 {
                c.bus.write32(CFG + 4 * i, 0);
            }
            for off in [0u32, 8, 16, 24, 32, 40, 48] {
                c.bus.write64(JOURNAL + off, 0);
            }
            for (index, target) in [
                HANDLER_IDLE,
                HANDLER_IDLE,
                HANDLER_REQUEST_CONNECT,
                HANDLER_CONNECTING,
                HANDLER_ADDRESS_WAIT,
                HANDLER_CONNECTED,
                HANDLER_IDLE,
            ]
            .into_iter()
            .enumerate()
            {
                c.bus.write32(STATE_TABLE + 4 * index as u32, target);
            }

            let state: u32;
            let mut channel = 0u32;
            let mut delta: i16 = 0;
            let mut local = 0u32;
            let mut config_index = 0u32;
            let mut unwind_target = 0u32;
            let mut unwind_selector = 0u32;
            match scenario {
                0 => state = 0,
                1 => state = 1,
                2 => state = 6,
                3 => state = 7,
                4 => state = 0x8000_0000,
                5 => state = 0xffff_ffff,
                6 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    config_index = 0;
                }
                7 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 1);
                    config_index = 1;
                }
                8 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0x1_0000_0000);
                    config_index = 0;
                }
                9 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    config_index = 0x007f_ffff;
                }
                10 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    config_index = 0xffff_ffff;
                }
                11 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 0);
                    c.bus.write64(CFG_CONN, 0);
                }
                12 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 0);
                    c.bus.write64(CFG_CONN, 0xdead_beef_2d00_0000);
                }
                13 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 0);
                    c.bus.write64(CFG_CONN, 0x2dff_ffff);
                }
                14 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    c.bus.write64(CFG_TYPE, 0x1234_5678_9abc_def0);
                    c.bus.write64(CFG_BBND, 1);
                    c.bus.write64(CFG_CONN, 0);
                }
                15 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    c.bus.write64(CFG_TYPE, 0xffff_ffff_0000_0001);
                    c.bus.write64(CFG_BBND, 0);
                    c.bus.write64(CFG_CONN, 0x8d12_3456);
                }
                16 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    c.bus.write64(CFG_BBND, 0x1_0000_0000_0001);
                    c.bus.write64(CFG_CONN, 0x1234_5678_2d00_0001);
                }
                17 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 0x1_0000_0000);
                    c.bus.write64(CFG_BBND, 0xffff_ffff);
                    c.bus.write64(CFG_CONN, 0);
                }
                18 => {
                    state = 4;
                    local = 0;
                }
                19 => {
                    state = 4;
                    local = 1;
                }
                20 => {
                    state = 4;
                    local = 0x8000_0000;
                }
                21 => {
                    state = 5;
                    channel = 0;
                }
                22 => {
                    state = 5;
                    channel = CHANNEL;
                    delta = 0;
                }
                23 => {
                    state = 5;
                    channel = CHANNEL;
                    delta = -8;
                }
                24 => {
                    state = 5;
                    channel = CHANNEL;
                    delta = 0x7ffc;
                }
                25 => {
                    state = 5;
                    channel = CHANNEL;
                    delta = i16::MIN;
                }
                26 => {
                    state = 0;
                    c.bus.write32(STATE_TABLE, 0x0025_5c00);
                }
                27 => {
                    state = 5;
                    c.bus.write32(STATE_TABLE + 5 * 4, 0x8000_0000);
                }
                28 => {
                    state = 3;
                    c.bus.write32(STATE_TABLE + 3 * 4, 0);
                }
                29 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    unwind_target = NET_CONN_IDLE;
                }
                30 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_ONLINE;
                }
                31 => {
                    state = 2;
                    c.bus.write64(CFG_ONLINE, 0);
                    unwind_target = NET_CONN_CONNECT;
                }
                32 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_HOST;
                }
                33 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_TYPE;
                }
                34 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    c.bus.write64(CFG_BBND, 1);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_BROADBAND;
                }
                35 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    c.bus.write64(CFG_HOST, 1);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_CONNECT;
                }
                36 => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 0);
                    c.bus.write64(CFG_CONN, 0x2d00_0000);
                    unwind_target = C_COMM_SYSTEM_SET_ERROR;
                }
                37 => {
                    state = 4;
                    local = 1;
                    unwind_target = C_COMM_SYSTEM_GET_LOCAL_ADDR;
                }
                38 => {
                    state = 0;
                    unwind_target = C_COMM_SYSTEM_SET_ERROR;
                }
                _ => {
                    state = 3;
                    c.bus.write64(CFG_ONLINE, 1);
                    unwind_target = NET_CONN_STATUS;
                    unwind_selector = STATUS_ONLINE;
                }
            }
            c.bus.write32(CFG_UNWIND_TARGET, unwind_target);
            c.bus.write32(CFG_UNWIND_SELECTOR, unwind_selector);
            c.bus.write32(CFG_LOCAL, local);

            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, CHANNEL, 0x20 / 4);
            fill(c, &mut r, VTABLE, 0x40 / 4);
            c.bus.write32(SELF, channel);
            c.bus.write32(SELF + CONFIG_INDEX, config_index);
            c.bus.write32(SELF + STATE, state);
            c.bus.write32(SELF + CONNECT_TIMER, timer);
            if channel != 0 {
                c.bus.write32(CHANNEL + CHANNEL_VTABLE, VTABLE);
                c.bus.write16(VTABLE + UPDATE_DELTA, delta as u16);
                c.bus.write32(VTABLE + UPDATE_METHOD, fakes::FAKE);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

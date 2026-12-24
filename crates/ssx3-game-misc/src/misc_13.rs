//! `misc_13` (misc), native (cluster n32, list `list-n32-misc-misc-13`): the comm-system
//! channel vtable dispatch, the message pool allocator/free-list, and the network connection
//! configuration/state helpers.
//!
//! The comm object, its pool free list, the channel table and the network connection counters
//! stay in guest RAM at their real layouts through the named offsets below. Calls into code that
//! is still register-level (`EAMutex_Lock`/`EAMutex_Unlock`, `NetConnQuery`, `NetConnStatus`,
//! `NetConnDisconnect`, and the same-unit `cCommSystem_Disconnect`) stay `gcall`s by address so
//! the call logs match the old bodies'. Virtual channel methods are dispatched through the
//! object's vtable slot at the old offset, with the old `this = channel + delta` adjustment.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and the register leftovers
//! of void-looking bodies (their final `v0` is preserved wherever the old body leaves one).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EAMutex_Lock` / `EAMutex_Unlock` (`0x003e_5700` / `0x003e_5760`).
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
/// `NetConnQuery` (`0x003f_3bc8`).
const NET_CONN_QUERY: u32 = 0x003f_3bc8;
/// `NetConnStatus` (`0x003f_3cc0`).
const NET_CONN_STATUS: u32 = 0x003f_3cc0;
/// `NetConnDisconnect` (`0x003f_40b8`).
const NET_CONN_DISCONNECT: u32 = 0x003f_40b8;
/// `cCommSystem_Disconnect` (`0x0025_5fa0`), called by address from `cCommSystem_Connect`.
const C_COMM_SYSTEM_DISCONNECT: u32 = 0x0025_5fa0;

// --- Guest data and named offsets. -----------------------------------------------------------

/// The network connection list and query count (`cCommSystem_Connect`'s query arguments).
const NET_CONNS: u32 = 0x0053_6790;
const NET_CONN_COUNT: u32 = 10;
/// `gp - 0x234`: `cCommSystem_mNumNetConn`, the published connection count word.
const GP_NUM_NET_CONN: u32 = 0x234;

/// `cCommSystem` layout offsets (pool and connection state).
const COMM_POOL_MUTEX: u32 = 0x4;
const COMM_POOL_HEAD: u32 = 0x18;
const COMM_CONFIG_INDEX: u32 = 0x1c;
const COMM_STATE: u32 = 0x20;
const COMM_CONNECT_TIMER: u32 = 0x24;
const COMM_ERROR: u32 = 0x28;
const COMM_BROADBAND: u32 = 0x2c;
const COMM_CONNECTION_TYPE: u32 = 0x30;

/// Channel object layout and its vtable slots.
const CHANNEL_VTABLE: u32 = 0x8;
const CHANNEL_STATUS_WORD: u32 = 0x4;
const RECV_DELTA: u32 = 0x38;
const RECV_METHOD: u32 = 0x3c;
const SEND_DELTA: u32 = 0x40;
const SEND_METHOD: u32 = 0x44;

/// Connection states and constants stored by `Connect` / `SetError`.
const STATE_IDLE: u32 = 1;
const STATE_CONNECTING: u32 = 2;
const STATE_ERROR: u32 = 6;
const CONNECT_TIMEOUT_TICKS: u32 = 0x2328;
const CONNECTION_TYPE_ONE: u32 = 1;

/// `Connect`'s status selector (`"addr"`) and the local-address validity mask.
const NET_CONN_STATUS_ADDR: u32 = u32::from_be_bytes(*b"addr");
const NET_CONN_STATUS_MASK: u64 = 0xffff_ffff_ffff_ff00;

/// `cCommSystem_ChannelRecv` (0x255dc0): dispatch the receive call on channel `index` through
/// the channel object's vtable (`obj = *(comm + index*4)`, `vt = *(obj + 8)`,
/// `this = obj + lh(vt + 0x38)`, method at `vt + 0x3c`) with `(buf, len)`. Returns the callee's
/// whole 64-bit `v0`.
pub fn c_comm_system_channel_recv(
    c: &mut Cpu,
    comm: u32,
    index: u32,
    buf: u32,
    len: u32,
) -> R<u64> {
    let channel = c.lw(comm.wrapping_add(index.wrapping_shl(2))) as u32;
    let vtable = c.lw(channel.wrapping_add(CHANNEL_VTABLE)) as u32;
    let delta = c.lh(vtable.wrapping_add(RECV_DELTA)) as u32;
    let method = c.lw(vtable.wrapping_add(RECV_METHOD)) as u32;
    let this = channel.wrapping_add(delta);
    gcall(c, method, [this, buf, len, len])?;
    Ok(c.g[V0][0])
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_comm_system_channel_recv(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let comm = arg(c, 0);
    let index = arg(c, 1);
    let buf = arg(c, 2);
    let len = arg(c, 3);
    let r = c_comm_system_channel_recv(c, comm, index, buf, len);
    done_u64(c, ra, r);
}

/// `cCommSystem_ChannelSend` (0x255e00): dispatch the send call on channel `index` through
/// the channel object's vtable (`this = obj + lh(vt + 0x40)`, method at `vt + 0x44`) with
/// `(buf, len)`. Returns the callee's whole 64-bit `v0`.
pub fn c_comm_system_channel_send(
    c: &mut Cpu,
    comm: u32,
    index: u32,
    buf: u32,
    len: u32,
) -> R<u64> {
    let channel = c.lw(comm.wrapping_add(index.wrapping_shl(2))) as u32;
    let vtable = c.lw(channel.wrapping_add(CHANNEL_VTABLE)) as u32;
    let delta = c.lh(vtable.wrapping_add(SEND_DELTA)) as u32;
    let method = c.lw(vtable.wrapping_add(SEND_METHOD)) as u32;
    let this = channel.wrapping_add(delta);
    gcall(c, method, [this, buf, len, len])?;
    Ok(c.g[V0][0])
}

fn a_c_comm_system_channel_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let comm = arg(c, 0);
    let index = arg(c, 1);
    let buf = arg(c, 2);
    let len = arg(c, 3);
    let r = c_comm_system_channel_send(c, comm, index, buf, len);
    done_u64(c, ra, r);
}

/// `cCommSystem_GetChannelStatus` (0x255e40): return 1 when the status word at `comm + 0x28`
/// is nonzero, else the `+4` word of the channel slot `*(comm + index*4)`.
pub fn c_comm_system_get_channel_status(c: &mut Cpu, comm: u32, index: u32) -> u32 {
    if c.lw(comm.wrapping_add(COMM_ERROR)) != 0 {
        return 1;
    }
    let channel = c.lw(comm.wrapping_add(index.wrapping_shl(2))) as u32;
    c.lw(channel.wrapping_add(CHANNEL_STATUS_WORD)) as u32
}

fn a_c_comm_system_get_channel_status(c: &mut Cpu) {
    let comm = arg(c, 0);
    let index = arg(c, 1);
    let v = c_comm_system_get_channel_status(c, comm, index);
    set_ret(c, v);
    ret(c);
}

/// `cCommSystem_PoolAlloc` (0x255e68): pop the head of the free list at `pool + 0x18` under the
/// pool mutex at `pool + 4`, clear the popped node's first word, and return the popped node
/// (whole 64-bit, as the old `lw` left it).
pub fn c_comm_system_pool_alloc(c: &mut Cpu, pool: u32) -> R<u64> {
    let mutex = pool.wrapping_add(COMM_POOL_MUTEX);
    gcall(c, EA_MUTEX_LOCK, [mutex])?;
    let head = c.lw(pool.wrapping_add(COMM_POOL_HEAD));
    let next = c.lw(head as u32);
    c.sw(pool.wrapping_add(COMM_POOL_HEAD), next);
    gcall(c, EA_MUTEX_UNLOCK, [mutex])?;
    c.sw(head as u32, 0);
    Ok(head)
}

fn a_c_comm_system_pool_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg(c, 0);
    let r = c_comm_system_pool_alloc(c, pool);
    done_u64(c, ra, r);
}

/// `cCommSystem_PoolFree` (0x255ec0): push `node` onto the free list at `pool + 0x18` under the
/// pool mutex at `pool + 4` (node `+4 = 0`, `+0 = old head`, `+8 = 0`, list head = node) and
/// return whatever `EAMutex_Unlock` leaves in `v0`.
pub fn c_comm_system_pool_free(c: &mut Cpu, pool: u32, node: u32) -> R<u64> {
    let mutex = pool.wrapping_add(COMM_POOL_MUTEX);
    gcall(c, EA_MUTEX_LOCK, [mutex])?;
    let head = c.lw(pool.wrapping_add(COMM_POOL_HEAD));
    c.sw(node.wrapping_add(4), 0);
    c.sw(node, head);
    c.sw(node.wrapping_add(8), 0);
    c.sw(pool.wrapping_add(COMM_POOL_HEAD), node as u64);
    gcall(c, EA_MUTEX_UNLOCK, [mutex])?;
    Ok(c.g[V0][0])
}

fn a_c_comm_system_pool_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg(c, 0);
    let node = arg(c, 1);
    let r = c_comm_system_pool_free(c, pool, node);
    done_u64(c, ra, r);
}

/// `NetConfig_QueryConnections` (0x255f20): query the network connections into the fixed list
/// `0x0053_6790` (count 10), publish the answer at `gp - 0x234`, and return 1.
pub fn net_config_query_connections(c: &mut Cpu, list_param: u32) -> R<u32> {
    gcall(c, NET_CONN_QUERY, [list_param, NET_CONNS, NET_CONN_COUNT])?;
    let count = c.g[V0][0] as u32;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_sub(GP_NUM_NET_CONN), count as u64);
    Ok(1)
}

fn a_net_config_query_connections(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let list_param = arg(c, 1);
    let r = net_config_query_connections(c, list_param);
    done_u32(c, ra, r);
}

/// `cCommSystem_Connect` (0x255f50): disconnect the current link, then publish the connect
/// parameters (config index, connection type 1, timeout `0x2328`, state 2, broadband 0) and
/// return 1.
pub fn c_comm_system_connect(c: &mut Cpu, comm: u32, config_index: u32) -> R<u32> {
    gcall(c, C_COMM_SYSTEM_DISCONNECT, [comm])?;
    c.sw(comm.wrapping_add(COMM_CONFIG_INDEX), config_index as u64);
    c.sw(
        comm.wrapping_add(COMM_CONNECTION_TYPE),
        CONNECTION_TYPE_ONE as u64,
    );
    c.sw(
        comm.wrapping_add(COMM_CONNECT_TIMER),
        CONNECT_TIMEOUT_TICKS as u64,
    );
    c.sw(comm.wrapping_add(COMM_STATE), STATE_CONNECTING as u64);
    c.sw(comm.wrapping_add(COMM_BROADBAND), 0);
    Ok(1)
}

fn a_c_comm_system_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let comm = arg(c, 0);
    let config_index = arg(c, 1);
    let r = c_comm_system_connect(c, comm, config_index);
    done_u32(c, ra, r);
}

/// `cCommSystem_Disconnect` (0x255fa0): if the config index at `comm + 0x1c` is non-negative,
/// set it to -1 and call `NetConnDisconnect`; then clear the error, set state 1 and clear the
/// connect timer. Returns 1.
pub fn c_comm_system_disconnect(c: &mut Cpu, comm: u32) -> R<u32> {
    let index = c.lw(comm.wrapping_add(COMM_CONFIG_INDEX));
    if (index as i64) >= 0 {
        c.sw(comm.wrapping_add(COMM_CONFIG_INDEX), 0xffff_ffff);
        gcall(c, NET_CONN_DISCONNECT, [comm])?;
    }
    c.sw(comm.wrapping_add(COMM_ERROR), 0);
    c.sw(comm.wrapping_add(COMM_STATE), STATE_IDLE as u64);
    c.sw(comm.wrapping_add(COMM_CONNECT_TIMER), 0);
    Ok(1)
}

fn a_c_comm_system_disconnect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let comm = arg(c, 0);
    let r = c_comm_system_disconnect(c, comm);
    done_u32(c, ra, r);
}

/// `cCommSystem_SetError` (0x255fe8): if the config index at `comm + 0x1c` is non-negative,
/// set it to -1 and call `NetConnDisconnect`; then publish the error word `reason`, set state 6
/// and clear the connect timer. Returns 6.
pub fn c_comm_system_set_error(c: &mut Cpu, comm: u32, reason: u32) -> R<u32> {
    let index = c.lw(comm.wrapping_add(COMM_CONFIG_INDEX));
    if (index as i64) >= 0 {
        c.sw(comm.wrapping_add(COMM_CONFIG_INDEX), 0xffff_ffff);
        gcall(c, NET_CONN_DISCONNECT, [comm, reason])?;
    }
    c.sw(comm.wrapping_add(COMM_ERROR), reason as u64);
    c.sw(comm.wrapping_add(COMM_STATE), STATE_ERROR as u64);
    c.sw(comm.wrapping_add(COMM_CONNECT_TIMER), 0);
    Ok(6)
}

fn a_c_comm_system_set_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let comm = arg(c, 0);
    let reason = arg(c, 1);
    let r = c_comm_system_set_error(c, comm, reason);
    done_u32(c, ra, r);
}

/// `cCommSystem_GetLocalAddr` (0x256038): clear `*out`, query `NetConnStatus("addr", 0, 0)`,
/// and when the answer has any bit outside its low byte set store it into `*out`. Returns the
/// masked status word (whole 64-bit, as the old body leaves in `v0`).
pub fn c_comm_system_get_local_addr(c: &mut Cpu, out: u32) -> R<u64> {
    c.sw(out, 0);
    gcall(c, NET_CONN_STATUS, [NET_CONN_STATUS_ADDR])?;
    let status = c.g[V0][0];
    let masked = status & NET_CONN_STATUS_MASK;
    if masked != 0 {
        c.sw(out, status);
    }
    Ok(masked)
}

fn a_c_comm_system_get_local_addr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out = arg(c, 1);
    let r = c_comm_system_get_local_addr(c, out);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_5dc0,
        a_c_comm_system_channel_recv,
        "cCommSystem_ChannelRecv",
    ),
    (
        0x0025_5e00,
        a_c_comm_system_channel_send,
        "cCommSystem_ChannelSend",
    ),
    (
        0x0025_5e40,
        a_c_comm_system_get_channel_status,
        "cCommSystem_GetChannelStatus",
    ),
    (
        0x0025_5e68,
        a_c_comm_system_pool_alloc,
        "cCommSystem_PoolAlloc",
    ),
    (
        0x0025_5ec0,
        a_c_comm_system_pool_free,
        "cCommSystem_PoolFree",
    ),
    (
        0x0025_5f20,
        a_net_config_query_connections,
        "NetConfig_QueryConnections",
    ),
    (0x0025_5f50, a_c_comm_system_connect, "cCommSystem_Connect"),
    (
        0x0025_5fa0,
        a_c_comm_system_disconnect,
        "cCommSystem_Disconnect",
    ),
    (
        0x0025_5fe8,
        a_c_comm_system_set_error,
        "cCommSystem_SetError",
    ),
    (
        0x0025_6038,
        a_c_comm_system_get_local_addr,
        "cCommSystem_GetLocalAddr",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_13`).
    const GATE: u32 = DATA + 0x49d0;
    const MAGIC: u32 = 0x5e32_002e;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_UNWIND: u32 = F + 0x20;
    const CFG_VALUE: u32 = F + 0x28;

    const COMM: u32 = F + 0x1000;
    const NODE: u32 = F + 0x2000;
    const NEXT_NODE: u32 = F + 0x2100;
    const OUT: u32 = F + 0x2200;
    const GP_STORE_BASE: u32 = F + 0x3000;
    const CHANNEL_ARR: u32 = F + 0x4000;
    const CHANNEL_VT: u32 = F + 0x5000;
    const CHANNEL_ITEM: u32 = F + 0x10000;
    const ITEM_STRIDE: u32 = 0x80;
    const VT_STRIDE: u32 = 0x40;

    const UNWOUND_PC: u32 = 0xdead_0000;

    const ENTRY_CHANNEL_RECV: u32 = 0x0025_5dc0;
    const ENTRY_CHANNEL_SEND: u32 = 0x0025_5e00;
    const ENTRY_STATUS: u32 = 0x0025_5e40;
    const ENTRY_POOL_ALLOC: u32 = 0x0025_5e68;
    const ENTRY_POOL_FREE: u32 = 0x0025_5ec0;
    const ENTRY_QUERY: u32 = 0x0025_5f20;
    const ENTRY_CONNECT: u32 = 0x0025_5f50;
    const ENTRY_DISCONNECT: u32 = 0x0025_5fa0;
    const ENTRY_SET_ERROR: u32 = 0x0025_5fe8;
    const ENTRY_GET_LOCAL_ADDR: u32 = 0x0025_6038;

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
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write64(CFG_VALUE, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc as u64;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc);
            }
        };
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn unwind_if_armed(c: &mut Cpu, target: u32) {
        if c.bus.read32(CFG_UNWIND) == target {
            c.pc = UNWOUND_PC;
        }
    }

    fn answer(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        c.g[V0][0] = c.bus.read64(CFG_VALUE);
        unwind_if_armed(c, target);
    }

    fn fake_mutex_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_lock),
                ssx3_ee::s14::f_003e5700__generated,
            );
        }
        answer(c, EA_MUTEX_LOCK);
    }

    fn fake_mutex_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        answer(c, EA_MUTEX_UNLOCK);
    }

    fn fake_net_conn_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_query),
                ssx3_ee::s14::f_003f3bc8__generated,
            );
        }
        answer(c, NET_CONN_QUERY);
    }

    fn fake_net_conn_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_status),
                ssx3_ee::s14::f_003f3cc0__generated,
            );
        }
        answer(c, NET_CONN_STATUS);
    }

    fn fake_net_conn_disconnect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_disconnect),
                ssx3_ee::s14::f_003f40b8__generated,
            );
        }
        answer(c, NET_CONN_DISCONNECT);
    }

    fn fake_comm_disconnect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_comm_disconnect),
                ssx3_ee::s06::f_00255fa0__generated,
            );
        }
        answer(c, C_COMM_SYSTEM_DISCONNECT);
    }

    fn arm() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3BC8),
                fake_net_conn_query,
                prev_cell(fake_net_conn_query),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3CC0),
                fake_net_conn_status,
                prev_cell(fake_net_conn_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F40B8),
                fake_net_conn_disconnect,
                prev_cell(fake_net_conn_disconnect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255FA0),
                fake_comm_disconnect,
                prev_cell(fake_comm_disconnect),
            );
        });
    }

    fn value_variant(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0000,
            3 => 0xffff_ffff,
            4 => 0x1234_5678_9abc_def0,
            _ => full64(r),
        }
    }

    fn fill_comm(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, COMM, 0x40 / 4);
    }

    // --- Channel vtable dispatch. -------------------------------------------------------------

    fn channel_fixture(c: &mut Cpu, seed: u32, entry: u32, send: bool) {
        let mut r = prepare(c, seed, entry);
        let index: u32 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0x4000_0000,
            5 => 0x4000_0001,
            6 => 0x4000_0002,
            _ => 0x8000_0003,
        };
        let delta: i16 = match (seed / 8) % 5 {
            0 => 0,
            1 => 0x10,
            2 => -0x10,
            3 => 0x7ff0,
            _ => i16::MIN,
        };
        let (delta_off, method_off) = if send {
            (SEND_DELTA, SEND_METHOD)
        } else {
            (RECV_DELTA, RECV_METHOD)
        };
        for i in 0..4u32 {
            let item = CHANNEL_ITEM + i * ITEM_STRIDE;
            let vt = CHANNEL_VT + i * VT_STRIDE;
            c.bus.write32(CHANNEL_ARR + i * 4, item);
            c.bus.write32(item + 8, vt);
            c.bus.write16(vt + delta_off, delta as u16);
            c.bus.write32(vt + method_off, fakes::FAKE);
        }
        let buf: u32 = match (seed / 3) % 4 {
            0 => F + 0x100,
            1 => 0,
            2 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        let len: u32 = match (seed / 5) % 4 {
            0 => 0,
            1 => 1,
            2 => 0x20,
            _ => r.next_u32(),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | CHANNEL_ARR as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | buf as u64;
        c.g[A3][0] = high_bits(&mut r, seed / 4) | len as u64;
    }

    pair!(
        old_channel_recv,
        new_channel_recv,
        ssx3_ee::s06::f_00255dc0__generated,
        a_c_comm_system_channel_recv
    );

    // Straight-line vtable dispatch; branches reached: channel index 0..3 with shift-wrap
    // indices 0x40000000..0x80000003 selecting the same slots, vtable deltas 0/0x10/-0x10/
    // 0x7ff0/i16::MIN, buf/len zero and nonzero, incoming high register words ignored.
    // Not reached: the caller-unwind return after the vtable call (the synthetic FAKE target
    // never unwinds).
    #[test]
    fn c_comm_system_channel_recv_boundary() {
        fakes::boundary(old_channel_recv, new_channel_recv, 64, &|c, seed| {
            channel_fixture(c, seed, ENTRY_CHANNEL_RECV, false);
        });
    }

    pair!(
        old_channel_send,
        new_channel_send,
        ssx3_ee::s06::f_00255e00__generated,
        a_c_comm_system_channel_send
    );

    // Straight-line vtable dispatch; branches reached: channel index 0..3 with shift-wrap
    // indices 0x40000000..0x80000003, vtable deltas 0/0x10/-0x10/0x7ff0/i16::MIN, buf/len zero
    // and nonzero, incoming high register words ignored. Not reached: caller-unwind return after
    // the vtable call (synthetic FAKE target never unwinds).
    #[test]
    fn c_comm_system_channel_send_boundary() {
        fakes::boundary(old_channel_send, new_channel_send, 64, &|c, seed| {
            channel_fixture(c, seed, ENTRY_CHANNEL_SEND, true);
        });
    }

    // --- GetChannelStatus. --------------------------------------------------------------------

    pair!(
        old_get_channel_status,
        new_get_channel_status,
        ssx3_ee::s06::f_00255e40__generated,
        a_c_comm_system_get_channel_status
    );

    // Leaf; branches reached: nonzero status word (+0x28) early return 1 (0,1,0x80000000,
    // 0x7fffffff, 0xffffffff, random), zero status word reading the channel slot's +4 word
    // (word variants 0/1/0x80000000/0x7fffffff/0xffffffff/random), index 0..3 and shift-wrap
    // 0x40000000..0x80000003, incoming high register words ignored.
    #[test]
    fn c_comm_system_get_channel_status_boundary() {
        fakes::boundary_mapped(
            old_get_channel_status,
            new_get_channel_status,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_STATUS);
                let status: u32 = match seed % 8 {
                    0 | 1 => 0,
                    2 => 1,
                    3 => 0x8000_0000,
                    4 => 0x7fff_ffff,
                    5 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let index: u32 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x4000_0000,
                    5 => 0x4000_0001,
                    6 => 0x4000_0002,
                    _ => 0x8000_0003,
                };
                for i in 0..4u32 {
                    let item = F + 0x2400 + i * 0x40;
                    c.bus.write32(COMM + i * 4, item);
                    let word = match (seed / 4 + i as u32) % 6 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0000,
                        3 => 0x7fff_ffff,
                        4 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(item + CHANNEL_STATUS_WORD, word);
                }
                c.bus.write32(COMM + COMM_ERROR, status);
                c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PoolAlloc / PoolFree. ----------------------------------------------------------------

    fn pool_alloc_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_POOL_ALLOC);
        arm();
        c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
        c.bus.write32(
            CFG_UNWIND,
            match seed % 8 {
                6 => EA_MUTEX_UNLOCK,
                7 => EA_MUTEX_LOCK,
                _ => 0,
            },
        );
        fill_comm(c, &mut r);
        let head: u32 = match seed % 5 {
            0 => NODE,
            1 => NODE | 0x8000_0000,
            2 => NEXT_NODE,
            3 => NEXT_NODE | 0x8000_0000,
            _ => NODE + 0x40,
        };
        let next: u32 = match (seed / 5) % 5 {
            0 => 0,
            1 => NEXT_NODE,
            2 => 0xdead_beef,
            3 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(head, next);
        c.bus.write32(head + 4, 0x5a5a_0004);
        c.bus.write32(COMM + COMM_POOL_HEAD, head);
        c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        old_pool_alloc,
        new_pool_alloc,
        ssx3_ee::s06::f_00255e68__generated,
        a_c_comm_system_pool_alloc
    );

    // Branches reached: mutex lock/unlock sequence, head pointer direct and kseg1-mirrored
    // (0x80000000 alias) returning sign-extended whole v0, next pointer zero/nonzero/high-bit,
    // unwind after lock (seed % 8 == 7) and after unlock (seed % 8 == 6), pool fields filled.
    #[test]
    fn c_comm_system_pool_alloc_boundary() {
        fakes::boundary(old_pool_alloc, new_pool_alloc, 96, &|c, seed| {
            pool_alloc_fixture(c, seed);
        });
    }

    fn pool_free_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_POOL_FREE);
        arm();
        c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
        c.bus.write32(
            CFG_UNWIND,
            match seed % 8 {
                6 => EA_MUTEX_UNLOCK,
                7 => EA_MUTEX_LOCK,
                _ => 0,
            },
        );
        fill_comm(c, &mut r);
        let head: u32 = match seed % 3 {
            0 => NODE,
            1 => NEXT_NODE,
            _ => NEXT_NODE | 0x8000_0000,
        };
        let node: u32 = match (seed / 3) % 6 {
            0 => NODE + 0x20,
            1 => NEXT_NODE + 0x20,
            2 => (NODE + 0x20) | 0x8000_0000,
            3 => COMM + 0x14,
            4 => COMM + 0x18,
            _ => NODE + 0x60,
        };
        for off in [0u32, 4, 8] {
            c.bus.write32(node + off, 0x5a5a_0000 + off);
        }
        c.bus.write32(COMM + COMM_POOL_HEAD, head);
        c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        old_pool_free,
        new_pool_free,
        ssx3_ee::s06::f_00255ec0__generated,
        a_c_comm_system_pool_free
    );

    // Branches reached: mutex lock/unlock sequence, node direct and kseg1-mirrored, node
    // aliasing the pool head (+0x14/+0x18) to check store order, old head direct/mirrored, unwind
    // after lock (seed % 8 == 7) and after unlock (seed % 8 == 6), returned v0 = unlock result.
    #[test]
    fn c_comm_system_pool_free_boundary() {
        fakes::boundary(old_pool_free, new_pool_free, 96, &|c, seed| {
            pool_free_fixture(c, seed);
        });
    }

    // --- NetConfig_QueryConnections. ----------------------------------------------------------

    pair!(
        old_net_query,
        new_net_query,
        ssx3_ee::s06::f_00255f20__generated,
        a_net_config_query_connections
    );

    // Branches reached: fixed query arguments (listParam, 0x00536790, 10), GP varied across
    // four in-fixture store slots, returned count stored low 32 bits (zero/nonzero/high-word
    // variants), unwind at NetConnQuery (seed % 9 == 8) leaving the prefill untouched, incoming
    // A0/A2/A3 and the high word of A1 ignored.
    #[test]
    fn net_config_query_connections_boundary() {
        fakes::boundary(old_net_query, new_net_query, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_QUERY);
            arm();
            c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
            c.bus
                .write32(CFG_UNWIND, if seed % 9 == 8 { NET_CONN_QUERY } else { 0 });
            let store = GP_STORE_BASE + (seed % 4) * 8;
            let gp = store.wrapping_add(GP_NUM_NET_CONN);
            c.g[GP][0] = high_bits(&mut r, seed) | gp as u64;
            c.bus.write32(gp.wrapping_sub(GP_NUM_NET_CONN), 0x5a5a_5a5a);
            let list: u32 = match (seed / 4) % 4 {
                0 => 0,
                1 => F + 0x2000,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed / 3) | list as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Connect / Disconnect / SetError. -----------------------------------------------------

    pair!(
        old_connect,
        new_connect,
        ssx3_ee::s06::f_00255f50__generated,
        a_c_comm_system_connect
    );

    // Branches reached: disconnect call then all five published words (+0x1c config index
    // 0/1/-1/0x80000000/random with incoming high word ignored, +0x30 = 1, +0x24 = 0x2328,
    // +0x20 = 2, +0x2c = 0), unwind at cCommSystem_Disconnect (seed % 7 == 6) leaving the
    // prefilled object untouched, return 1.
    #[test]
    fn c_comm_system_connect_boundary() {
        fakes::boundary(old_connect, new_connect, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CONNECT);
            arm();
            c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
            c.bus.write32(
                CFG_UNWIND,
                if seed % 7 == 6 {
                    C_COMM_SYSTEM_DISCONNECT
                } else {
                    0
                },
            );
            fill_comm(c, &mut r);
            c.bus.write32(COMM + COMM_CONFIG_INDEX, 0x5a5a_001c);
            c.bus.write32(COMM + COMM_STATE, 0x5a5a_0020);
            c.bus.write32(COMM + COMM_CONNECT_TIMER, 0x5a5a_0024);
            c.bus.write32(COMM + COMM_BROADBAND, 0x5a5a_002c);
            c.bus.write32(COMM + COMM_CONNECTION_TYPE, 0x5a5a_0030);
            let cfg: u32 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | cfg as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_disconnect,
        new_disconnect,
        ssx3_ee::s06::f_00255fa0__generated,
        a_c_comm_system_disconnect
    );

    // Branches reached: config index negative (0xffffffff, 0x80000000, 0xfffffffe, random with
    // bit 31 set) skips the call and leaves the index, non-negative (0, 1, 0x7fffffff, random)
    // stores -1 and calls NetConnDisconnect, then clears +0x28, sets +0x20 = 1 and +0x24 = 0;
    // unwind at NetConnDisconnect (seed % 7 == 6) stops after the -1 store; returns 1.
    #[test]
    fn c_comm_system_disconnect_boundary() {
        fakes::boundary(old_disconnect, new_disconnect, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DISCONNECT);
            arm();
            c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
            c.bus.write32(
                CFG_UNWIND,
                if seed % 7 == 6 {
                    NET_CONN_DISCONNECT
                } else {
                    0
                },
            );
            fill_comm(c, &mut r);
            let index: u32 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x7fff_ffff,
                3 => 0xffff_ffff,
                4 => 0x8000_0000,
                5 => 0xffff_fffe,
                6 => r.next_u32() | 0x8000_0000,
                _ => r.next_u32() & 0x7fff_ffff,
            };
            c.bus.write32(COMM + COMM_CONFIG_INDEX, index);
            c.bus.write32(COMM + COMM_STATE, 0x5a5a_0020);
            c.bus.write32(COMM + COMM_CONNECT_TIMER, 0x5a5a_0024);
            c.bus.write32(COMM + COMM_ERROR, 0x5a5a_0028);
            c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_set_error,
        new_set_error,
        ssx3_ee::s06::f_00255fe8__generated,
        a_c_comm_system_set_error
    );

    // Branches reached: config index negative skips the call, non-negative stores -1 and calls
    // NetConnDisconnect, then stores reason at +0x28 (0/1/0x2d/0xdeadbeef/0x80000000/random with
    // incoming high word ignored), sets +0x20 = 6 and +0x24 = 0; unwind at NetConnDisconnect
    // (seed % 7 == 6) stops after the -1 store; returns 6.
    #[test]
    fn c_comm_system_set_error_boundary() {
        fakes::boundary(old_set_error, new_set_error, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SET_ERROR);
            arm();
            c.bus.write64(CFG_VALUE, value_variant(&mut r, seed));
            c.bus.write32(
                CFG_UNWIND,
                if seed % 7 == 6 {
                    NET_CONN_DISCONNECT
                } else {
                    0
                },
            );
            fill_comm(c, &mut r);
            let index: u32 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x7fff_ffff,
                3 => 0xffff_ffff,
                4 => 0x8000_0000,
                5 => 0xffff_fffe,
                6 => r.next_u32() | 0x8000_0000,
                _ => r.next_u32() & 0x7fff_ffff,
            };
            c.bus.write32(COMM + COMM_CONFIG_INDEX, index);
            c.bus.write32(COMM + COMM_STATE, 0x5a5a_0020);
            c.bus.write32(COMM + COMM_CONNECT_TIMER, 0x5a5a_0024);
            c.bus.write32(COMM + COMM_ERROR, 0x5a5a_0028);
            let reason: u32 = match (seed / 8) % 6 {
                0 => 0,
                1 => 1,
                2 => 0x2d,
                3 => 0xdead_beef,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | COMM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | reason as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- GetLocalAddr. ------------------------------------------------------------------------

    pair!(
        old_get_local_addr,
        new_get_local_addr,
        ssx3_ee::s06::f_00256038__generated,
        a_c_comm_system_get_local_addr
    );

    // Branches reached: status with no bits above the low byte (0, 0xa5) leaves *out zero and
    // returns 0; status with upper bits set stores the full status low word and returns the
    // masked whole-64 word (0xc0a80102, 0xffffffff, 0x80000000, 0x123456789abcdef0,
    // 0xffffffff00000001, 0x0000000100000000, random); initial *out clear before the call; unwind
    // at NetConnStatus (seed % 9 == 8) stops after the clear with the callee's v0; incoming high
    // words of A1 ignored.
    #[test]
    fn c_comm_system_get_local_addr_boundary() {
        fakes::boundary(old_get_local_addr, new_get_local_addr, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GET_LOCAL_ADDR);
            arm();
            let status: u64 = match seed % 12 {
                0 | 1 => 0,
                2 => 0x0000_0000_0000_00a5,
                3 => 0x0000_0000_c0a8_0102,
                4 => 0x0000_0000_ffff_ffff,
                5 => 0x0000_0000_8000_0000,
                6 => 0x0000_0000_0000_ff00,
                7 => 0x1234_5678_9abc_def0,
                8 => 0xffff_ffff_0000_0001,
                9 => 0x0000_0001_0000_0000,
                10 => 0x0000_0000_0000_00a5,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_VALUE, status);
            c.bus
                .write32(CFG_UNWIND, if seed % 9 == 8 { NET_CONN_STATUS } else { 0 });
            c.bus.write32(OUT, 0x5a5a_5a5a);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}

//! `bxstringctor_4` (bx), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstringctor-4`): the three cSetupMan brag-message posters, the two path
//! default-field initialisers, the empty injected-path hook and the near-AI-path thunk.
//!
//! The setup manager's list head (`*(gp - 0xc8) + 0xf0`) and the message/list nodes stay in
//! guest RAM at their real layouts and are read through the named offsets below. Callees that
//! are still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit calls included), so the call logs match the generated bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! scratch stack copies of the list head and node (the old body's `sw(sp, node)`), the
//! incoming `v1` leftover of `Path_InitAIFields` (`cAIPath::PathAttributes` is the live `v0`),
//! and stale argument registers for callees that ignore them. Kernel services: none.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{with_ai_path, with_track_path};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemAllocNamed` / `cMemMan_alloc(size, name, flags, 0)` (0x317d70).
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
/// `cSetupMan_SendCharacterMsg(self, 0xc, msg_type, 0)` (0x264e50).
const SEND_CHARACTER_MSG: u32 = 0x0026_4e50;
/// `PathData_FindNearAIPaths(d, p, out, max, enabledOnly)` (0x26afb8).
const PATH_DATA_FIND_NEAR_AI_PATHS: u32 = 0x0026_afb8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0xc8` holds the setup manager pointer (`D_004A3028`).
const GP_SETUP_MANAGER_NEG: u32 = 0xc8;
/// Setup manager list head (`manager + 0xf0`).
const MGR_LIST_HEAD: u32 = 0xf0;
/// Allocation flags passed to `EA_MemAllocNamed`.
const ALLOC_FLAGS: u64 = 0x2000_0000;
/// Allocation name tags.
const ALLOC_MSG_NAME: u64 = 0x0048_0f18;
const ALLOC_LIST_NAME: u64 = 0x0048_04a8;
/// Message kinds and vtables.
const MSG_KIND_FB: u32 = 0xfb;
const MSG_KIND_FE: u32 = 0xfe;
const MSG_VT_FB: u32 = 0x0048_1150;
const MSG_VT_FE: u32 = 0x0048_13c0;
/// Message layout (`sMsg`: type, vtable, flag, row).
const MSG_KIND: u32 = 0x00;
const MSG_VTABLE: u32 = 0x04;
const MSG_FLAG: u32 = 0x08;
const MSG_ROW: u32 = 0x0c;
/// List node layout (`sMsgList`: head link, next link, message).
const NODE_HEAD: u32 = 0x00;
const NODE_NEXT: u32 = 0x04;
const NODE_MESSAGE: u32 = 0x08;
/// Allocated message and list-node sizes.
const MSG_SIZE_ROW: u64 = 0x10;
const MSG_SIZE_FE: u64 = 0x0c;
const NODE_SIZE: u64 = 0x0c;

/// `cAIPath` default fields (`PathAttributes = 46`, `IsResetPath = 1`).
const AI_PATH_DEFAULT_ATTRIBUTES: u32 = 0x2e;
const AI_PATH_DEFAULT_IS_RESET_PATH: i32 = 1;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// `EA_MemAllocNamed(size, name, 0x2000_0000, 0)`, returning the low 32-bit node pointer.
fn alloc_node(c: &mut Cpu, size: u64, name: u64) -> R<u32> {
    let p = call_full(c, MEM_MAN_ALLOC, [size, name, ALLOC_FLAGS, 0, 0, 0, 0, 0])?;
    Ok(p as u32)
}

/// Common tail of the setup-man message posters: link `msg` at `node + 8` when that address
/// is nonzero (wrapping `node + 8`), then splice `node` before `head` in the doubly-linked
/// list, keeping the old write and re-read order; returns the old body's final `sx(head)`.
fn splice_after_head(c: &mut Cpu, head: u32, msg: u32, node: u32) -> u64 {
    if node.wrapping_add(NODE_MESSAGE) != 0 {
        c.sw(node.wrapping_add(NODE_MESSAGE), msg as u64);
    }
    c.sw(node.wrapping_add(NODE_HEAD), head as u64);
    let next = c.lw(head.wrapping_add(NODE_NEXT));
    c.sw(node.wrapping_add(NODE_NEXT), next);
    let next_again = c.lw(head.wrapping_add(NODE_NEXT)) as u32;
    c.sw(next_again, node as u64);
    c.sw(head.wrapping_add(NODE_NEXT), node as u64);
    sx(head)
}

/// The head word of the setup manager list (`*(*(gp - 0xc8) + 0xf0)`).
fn setup_manager_head(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32
}

// --- cSetupMan_HostRecvMsg7 (0x00269478). ------------------------------------------------------

/// Shared body of the two `0xFB` row-message posters: allocate the `0x10`-byte message, fill
/// kind/vtable/flag/row, allocate the `0xc`-byte list node, link the message and splice the node
/// after the setup manager's head.
fn row_message(c: &mut Cpu, row: u32, kind: u32, vtable: u32) -> R<u64> {
    let msg = alloc_node(c, MSG_SIZE_ROW, ALLOC_MSG_NAME)?;
    c.sw(msg.wrapping_add(MSG_KIND), kind as u64);
    c.sw(msg.wrapping_add(MSG_FLAG), 1);
    c.sw(msg.wrapping_add(MSG_VTABLE), vtable as u64);
    c.sw(msg.wrapping_add(MSG_ROW), row as u64);
    let head = setup_manager_head(c);
    let node = alloc_node(c, NODE_SIZE, ALLOC_LIST_NAME)?;
    Ok(splice_after_head(c, head, msg, node))
}

/// `void cSetupMan_HostRecvMsg7(self, int row)` (0x269478): queue row message `0xFB`.
pub fn csetupman_host_recv_msg7(c: &mut Cpu, row: u32) -> R<u64> {
    row_message(c, row, MSG_KIND_FB, MSG_VT_FB)
}

// --- cSetupMan_HostRecvMsg13 (0x002696f8). -----------------------------------------------------

/// `void cSetupMan_HostRecvMsg13(self, int* msg)` (0x2696f8): read the state word at `self`,
/// replace an 8 with 7, forward `(self, 0xc, state, 0)` through `cSetupMan_SendCharacterMsg`,
/// then queue a `0xFE` message node (`0xc` bytes) after the manager's head.
pub fn csetupman_host_recv_msg13(c: &mut Cpu, this_full: u64) -> R<u64> {
    let obj = this_full as u32;
    if c.lw(obj) as u32 == 8 {
        c.sw(obj, 7);
    }
    let kind = c.lw(obj);
    call_full(c, SEND_CHARACTER_MSG, [this_full, 0xc, kind, 0, 0, 0, 0, 0])?;
    let msg = alloc_node(c, MSG_SIZE_FE, ALLOC_MSG_NAME)?;
    c.sw(msg.wrapping_add(MSG_KIND), MSG_KIND_FE as u64);
    c.sw(msg.wrapping_add(MSG_FLAG), 1);
    c.sw(msg.wrapping_add(MSG_VTABLE), MSG_VT_FE as u64);
    let head = setup_manager_head(c);
    let node = alloc_node(c, NODE_SIZE, ALLOC_LIST_NAME)?;
    Ok(splice_after_head(c, head, msg, node))
}

// --- cSetupMan_ClientRecvMsg6 (0x002697d0). ----------------------------------------------------

/// `void cSetupMan_ClientRecvMsg6(self, int row)` (0x2697d0): queue row message `0xFB`.
pub fn csetupman_client_recv_msg6(c: &mut Cpu, row: u32) -> R<u64> {
    row_message(c, row, MSG_KIND_FB, MSG_VT_FB)
}

// --- Path_InitAIFields (0x00269ec0). -----------------------------------------------------------

/// `void cAIPath::populateDataWithDefaults()` (0x269ec0): set `PathAttributes = 46` and
/// `IsResetPath = 1`; the old body leaves `46` in `v0`.
pub fn path_init_ai_fields(c: &mut Cpu, this: u32) -> u32 {
    with_ai_path(c, this, |p| {
        p.attributes = AI_PATH_DEFAULT_ATTRIBUTES as i32;
        p.is_reset_path = AI_PATH_DEFAULT_IS_RESET_PATH;
    });
    AI_PATH_DEFAULT_ATTRIBUTES
}

// --- Path_InitTrackFields (0x0026a068). --------------------------------------------------------

/// `void cTrackPath::populateDataWithDefaults()` (0x26a068): clear `BaseDistanceLeft` (`+0x38`).
pub fn path_init_track_fields(c: &mut Cpu, this: u32) {
    with_track_path(c, this, |p| p.base_distance_left = 0.0);
}

// --- PathData_EmptyHook (0x0026ada0). ----------------------------------------------------------

/// `void cPathSys::removeInjectedPathFile()` (0x26ada0): empty body.
pub fn path_data_empty_hook() {}

// --- PathData_FindNearAIPaths_Thunk (0x0026af98). ----------------------------------------------

/// `int PathData_FindNearAIPaths_Thunk(const PathData* d, const Vec3* p, AIPath** out, int max)`
/// (0x26af98): forward the incoming `a0`..`a3` lanes and `t0 = 1` to `PathData_FindNearAIPaths`
/// and return its whole `v0`.
pub fn path_data_find_near_ai_paths_thunk(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    call_full(
        c,
        PATH_DATA_FIND_NEAR_AI_PATHS,
        [a0, a1, a2, a3, 1, 0, 0, 0],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_csetupman_host_recv_msg7(c: &mut Cpu) {
    adapt(c, e_csetupman_host_recv_msg7)
}

fn e_csetupman_host_recv_msg7(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetupman_host_recv_msg7(c, a.w(1))?))
}

fn a_csetupman_host_recv_msg13(c: &mut Cpu) {
    adapt(c, e_csetupman_host_recv_msg13)
}

fn e_csetupman_host_recv_msg13(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetupman_host_recv_msg13(c, a.d(0))?))
}

fn a_csetupman_client_recv_msg6(c: &mut Cpu) {
    adapt(c, e_csetupman_client_recv_msg6)
}

fn e_csetupman_client_recv_msg6(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetupman_client_recv_msg6(c, a.w(1))?))
}

fn a_path_init_ai_fields(c: &mut Cpu) {
    adapt(c, e_path_init_ai_fields)
}

fn e_path_init_ai_fields(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_init_ai_fields(c, a.w(0))))
}

fn a_path_init_track_fields(c: &mut Cpu) {
    adapt(c, e_path_init_track_fields)
}

fn e_path_init_track_fields(c: &mut Cpu, a: &Args) -> Done {
    path_init_track_fields(c, a.w(0));
    Ok(Out::VOID)
}

fn a_path_data_empty_hook(c: &mut Cpu) {
    let ra = c.g[RA][0];
    path_data_empty_hook();
    done_void(c, ra);
}

fn a_path_data_find_near_ai_paths_thunk(c: &mut Cpu) {
    adapt(c, e_path_data_find_near_ai_paths_thunk)
}

fn e_path_data_find_near_ai_paths_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_data_find_near_ai_paths_thunk(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// PathData_FindNearAIPaths_Thunk called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_find_near_ai_paths_thunk(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026af98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_find_near_ai_paths_thunk)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_data_find_near_ai_paths_thunk(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_EmptyHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_empty_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ada0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_empty_hook)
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
        let ra = c.g[RA][0];
        path_data_empty_hook();
        done_void(c, ra);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_9478,
        a_csetupman_host_recv_msg7,
        "cSetupMan_HostRecvMsg7",
    ),
    (
        0x0026_96f8,
        a_csetupman_host_recv_msg13,
        "cSetupMan_HostRecvMsg13",
    ),
    (
        0x0026_97d0,
        a_csetupman_client_recv_msg6,
        "cSetupMan_ClientRecvMsg6",
    ),
    (0x0026_9ec0, a_path_init_ai_fields, "Path_InitAIFields"),
    (
        0x0026_a068,
        a_path_init_track_fields,
        "Path_InitTrackFields",
    ),
    (0x0026_ada0, a_path_data_empty_hook, "PathData_EmptyHook"),
    (
        0x0026_af98,
        a_path_data_find_near_ai_paths_thunk,
        "PathData_FindNearAIPaths_Thunk",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row
    /// `bxstringctor_4`).
    const GATE: u32 = DATA + 0x41e0;
    const MAGIC: u32 = 0x5e29_000a;

    /// This module's private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = F;
    const JOURNAL: u32 = F + 0x10;
    const CFG: u32 = F + 0x40;
    const MGR: u32 = F + 0x400;
    const MGR2: u32 = F + 0x500;
    const HEAD: u32 = F + 0x700;
    const NEXT: u32 = F + 0x780;
    const HEAD2: u32 = F + 0x800;
    const NEXT2: u32 = F + 0x880;
    const HEAD3: u32 = F + 0x900;
    const NEXT3: u32 = F + 0x980;
    const MSG: u32 = F + 0xc00;
    const NODE: u32 = F + 0xd00;
    const ALLOC_COUNT: u32 = F + 0xe00;
    const LINK: u32 = F + 0xe80;
    const OBJ: u32 = F + 0x2200;
    const THIS_AI: u32 = F + 0x2000;
    const THIS_TRACK: u32 = F + 0x2100;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Gated callee fakes. ------------------------------------------------------------------

    fn fake_gate(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// `EA_MemAllocNamed`: return the configured message/node pointer by allocation index
    /// (first allocation message, second node), optionally changing the manager head and the
    /// gp manager slot on the first allocation so a wrong read order shows in RAM.
    fn fake_mem_alloc(c: &mut Cpu) {
        if !fake_gate(c) {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7d70, ra);
        let n = c.bus.read32(ALLOC_COUNT);
        c.bus.write32(ALLOC_COUNT, n.wrapping_add(1));
        if n == 0 {
            let mode = c.bus.read32(CFG);
            if mode & 1 != 0 {
                let next_head = if mode & 2 != 0 { HEAD3 } else { HEAD2 };
                c.bus.write32(MGR.wrapping_add(MGR_LIST_HEAD), next_head);
            }
            if mode & 2 != 0 {
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR2);
            }
        }
        let ptr = if n % 2 == 0 {
            c.bus.read32(CFG + 4)
        } else {
            c.bus.read32(CFG + 8)
        };
        c.g[V0][0] = sx(ptr);
    }

    /// `cSetupMan_SendCharacterMsg`: journal the state word at `self` at call time and log the
    /// call.
    fn fake_send_character_msg(c: &mut Cpu) {
        if !fake_gate(c) {
            return fall_back(c);
        }
        let obj = c.g[A0][0] as u32;
        let state = c.lw(obj) as u32;
        c.bus.write32(JOURNAL, state);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0026_4e50, ra);
    }

    /// `PathData_FindNearAIPaths`: journal the fifth argument `t0` into RAM (the call log does
    /// not compare `t0`..`t3`) and answer a noncanonical whole 64-bit `v0` that depends on the
    /// forwarded lanes.
    fn fake_find_near_ai_paths(c: &mut Cpu) {
        if !fake_gate(c) {
            return fall_back(c);
        }
        let t0 = c.g[T0][0];
        c.bus.write32(JOURNAL, t0 as u32);
        c.bus.write32(JOURNAL + 4, (t0 >> 32) as u32);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0026_afb8, ra);
        let h = fakes::mix(
            c.g[A0][0]
                ^ c.g[A1][0].rotate_left(11)
                ^ c.g[A2][0].rotate_left(23)
                ^ c.g[A3][0].rotate_left(37)
                ^ t0,
        );
        c.g[V0][0] = 0xdead_beef_0000_0000u64 ^ (h & 0xffff_ffff);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_mem_alloc);
            hook(0x0026_4e50, fake_send_character_msg);
            hook(0x0026_afb8, fake_find_near_ai_paths);
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// The setup-man manager/list/message fixture shared by the three message posters.
    fn setup_alloc_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MGR, 0x40);
        fill(c, r, MGR2, 0x40);
        fill(c, r, HEAD, 0x20);
        fill(c, r, NEXT, 0x20);
        fill(c, r, HEAD2, 0x20);
        fill(c, r, NEXT2, 0x20);
        fill(c, r, HEAD3, 0x20);
        fill(c, r, NEXT3, 0x20);
        fill(c, r, MSG, 0x20);
        fill(c, r, NODE, 0x20);
        fill(c, r, LINK, 0x20);
        put32(c, GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR);
        put32(c, MGR.wrapping_add(MGR_LIST_HEAD), HEAD);
        put32(c, MGR2.wrapping_add(MGR_LIST_HEAD), HEAD2);
        put32(c, HEAD.wrapping_add(NODE_NEXT), LINK);
        put32(c, HEAD2.wrapping_add(NODE_NEXT), NEXT2);
        put32(c, HEAD3.wrapping_add(NODE_NEXT), NEXT3);
        put32(c, MSG.wrapping_add(NODE_NEXT), LINK);
        put32(c, NODE.wrapping_add(NODE_NEXT), LINK);
        put32(c, CFG, seed % 4);
        put32(c, ALLOC_COUNT, 0);
    }

    /// Configure message/node pointers (with aliases and the `node + 8` wrap case) and the
    /// manager head (zero, real head or an alias of the message/node) for a poster fixture.
    fn poster_pointers(c: &mut Cpu, seed: u32) {
        let alias = (seed / 4) % 4;
        let (msg, mut node) = match alias {
            0 => (MSG, NODE),
            1 => (MSG, MSG),
            2 => (NODE, MSG),
            _ => (MSG, NODE),
        };
        if seed % 16 == 0 {
            node = 0xffff_fff8;
        }
        let head = match (seed / 16) % 5 {
            0 => 0,
            1 => HEAD,
            2 => NODE,
            3 => MSG,
            _ => HEAD,
        };
        put32(c, CFG + 4, msg);
        put32(c, CFG + 8, node);
        put32(c, MGR.wrapping_add(MGR_LIST_HEAD), head);
        // Keep the other manager head consistent with the selected one.
        put32(c, MGR2.wrapping_add(MGR_LIST_HEAD), HEAD2);
    }

    fn setup_row_poster(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        setup_alloc_fixture(c, &mut r, seed);
        poster_pointers(c, seed);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    // --- 1. cSetupMan_HostRecvMsg7 (0x00269478). ----------------------------------------------
    // Branches: message stores then manager/head read; CFG mode 0..3 mutating the manager head
    // and/or gp manager slot on the first allocation; head 0/HEAD/NODE/MSG aliases; msg/node
    // alias variants and node=0xffff_fff8 (`node + 8` wrap skip); whole high garbage in incoming
    // lanes and row high bits ignored for the stored word; both allocations faked.
    pair!(new_csetupman_host_recv_msg7, a_csetupman_host_recv_msg7);

    #[test]
    fn csetupman_host_recv_msg7_boundary() {
        fakes::boundary(new_csetupman_host_recv_msg7, 80, &|c, seed| {
            setup_row_poster(c, seed, 0x0026_9478)
        });
    }

    // --- 2. cSetupMan_HostRecvMsg13 (0x002696f8). ---------------------------------------------
    // Branches: state word == 8 (store 7) vs other values (0, 7, 0x8000_0000, 0xffff_ffff,
    // random odd); state re-read for the SendCharacterMsg argument and journaled at call time;
    // CFG mode 0..3 manager head/gp mutations on the first allocation; head/msg/node aliases and
    // node=0xffff_fff8 wrap skip; whole high garbage in the incoming a0 forwarded to the callee.
    pair!(new_csetupman_host_recv_msg13, a_csetupman_host_recv_msg13);

    #[test]
    fn csetupman_host_recv_msg13_boundary() {
        fakes::boundary(new_csetupman_host_recv_msg13, 90, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_96f8, 0);
            c.pc = 0x0026_96f8;
            arm(c);
            setup_alloc_fixture(c, &mut r, seed);
            poster_pointers(c, seed);
            let state = if seed % 3 == 0 {
                8
            } else {
                match (seed / 3) % 5 {
                    0 => 0,
                    1 => 7,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                }
            };
            put32(c, OBJ, state);
            let hi = if seed % 3 == 0 { high_bits(&mut r) } else { 0 };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- 3. cSetupMan_ClientRecvMsg6 (0x002697d0). --------------------------------------------
    // Same shared row-poster body and branches as HostRecvMsg7.
    pair!(new_csetupman_client_recv_msg6, a_csetupman_client_recv_msg6);

    #[test]
    fn csetupman_client_recv_msg6_boundary() {
        fakes::boundary(new_csetupman_client_recv_msg6, 80, &|c, seed| {
            setup_row_poster(c, seed, 0x0026_97d0)
        });
    }

    // --- 4. Path_InitAIFields (0x00269ec0). ---------------------------------------------------
    // Leaf: writes PathAttributes = 46 and IsResetPath = 1 at +0x38/+0x3c; incoming high bits of
    // a0 ignored; live v0 = 46.
    pair!(new_path_init_ai_fields, a_path_init_ai_fields);

    #[test]
    fn path_init_ai_fields_00269ec0_boundary() {
        fakes::boundary_mapped(
            new_path_init_ai_fields,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_9ec0, 0);
                c.pc = 0x0026_9ec0;
                fill(c, &mut r, THIS_AI, 0x10);
                let hi = if seed % 3 == 0 { high_bits(&mut r) } else { 0 };
                c.g[A0][0] = hi | THIS_AI as u64;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 5. Path_InitTrackFields (0x0026a068). ------------------------------------------------
    // Leaf: clears BaseDistanceLeft (+0x38) to zero; incoming high bits of a0 ignored; v0 left
    // untouched.
    pair!(new_path_init_track_fields, a_path_init_track_fields);

    #[test]
    fn path_init_track_fields_0026a068_boundary() {
        fakes::boundary_mapped(
            new_path_init_track_fields,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a068, 0);
                c.pc = 0x0026_a068;
                fill(c, &mut r, THIS_TRACK, 0x10);
                let hi = if seed % 3 == 0 { high_bits(&mut r) } else { 0 };
                c.g[A0][0] = hi | THIS_TRACK as u64;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. PathData_EmptyHook (0x0026ada0). --------------------------------------------------
    // Empty leaf: no memory writes; incoming v0 and ra left untouched.
    pair!(new_path_data_empty_hook, a_path_data_empty_hook);

    #[test]
    fn path_data_empty_hook_boundary() {
        fakes::boundary_mapped(
            new_path_data_empty_hook,
            40,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ada0, 0);
                c.pc = 0x0026_ada0;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. PathData_FindNearAIPaths_Thunk (0x0026af98). --------------------------------------
    // Straight-line thunk: whole a0..a3 forwarded, t0 forced to 1 (journaled in RAM because the
    // oracle does not compare t0..t3), incoming t1..t3 ignored, whole 64-bit noncanonical v0 of
    // the callee returned unchanged.
    pair!(
        new_path_data_find_near_ai_paths_thunk,
        a_path_data_find_near_ai_paths_thunk
    );

    #[test]
    fn path_data_find_near_ai_paths_thunk_boundary() {
        fakes::boundary(new_path_data_find_near_ai_paths_thunk, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_af98, 0);
            c.pc = 0x0026_af98;
            arm(c);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = if seed % 3 == 0 { 1 } else { full64(&mut r) | 2 };
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }
}

//! `worldpainterquery` (world painter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpainterquery-1`): the queued-query travel-distance reset.
//!
//! The queries are typed state (`WorldPainterQuery`, adopted by their constructor): each one's
//! `m_data` and `m_next` are read through `query_data`/`read_query` (typed when live, the guest
//! words otherwise). The query list head (`gp + 0x790`) and the gp-relative `-99999.0f` reset
//! literal (`gp - 0x428c`) stay guest words. The data's travel-distance word is changed through
//! the typed query data (`with_travel`). The loop reads the literal once before walking the list
//! and writes each destination word before loading the next link (alias order preserved).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers, and the old cycle-driven event-delivery check at the loop back edge
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::ret;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world_painter::{query_data, read_query, with_travel};

// --- Guest globals and field offsets. ----------------------------------------------------------

/// `gp + 0x790`: `cWorldPainterQuery_m_queryListStart`, the head of the queued query list.
const GP_QUERY_LIST_HEAD: u32 = 0x790;
/// `gp - 0x428c`: the `-99999.0f` travel-distance reset literal.
const GP_TRAVEL_RESET: u32 = 0x428c;

/// `cWorldPainterQuery` fields (`m_data`, `m_next`), for the fixtures.
#[cfg(test)]
const QUERY_DATA: u32 = 0x00;
#[cfg(test)]
const QUERY_NEXT: u32 = 0x14;

// --- WorldPainterQuery_ResetList (0x2c03a8). ---------------------------------------------------

/// `void WorldPainterQuery_ResetList(void)` (0x2c03a8, `cWorldPainterQuery_reset`): walk the
/// queued query list from `gp + 0x790` and store the gp-relative `-99999.0f` reset literal into
/// each query's `m_data->m_wpTravelDistance`. Returns the old body's leftover `v0`: the last
/// loaded data pointer sign-extended to 64 bits, or `None` when the list is empty and the
/// generated body leaves `v0` untouched.
pub fn world_painter_query_reset_list(c: &mut Cpu) -> Option<u64> {
    let gp = c.g[GP][0] as u32;
    let mut node = c.bus.read32(gp.wrapping_add(GP_QUERY_LIST_HEAD));
    if node == 0 {
        return None;
    }
    let reset = c.bus.read32(gp.wrapping_sub(GP_TRAVEL_RESET));
    let mut last: u64;
    loop {
        let data = query_data(c, node);
        with_travel(c, data, |t| *t = FpuF32(reset));
        last = sx(data);
        node = read_query(c, node, |q| q.next);
        if node == 0 {
            break;
        }
    }
    Some(last)
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_world_painter_query_reset_list(c: &mut Cpu) {
    if let Some(v) = world_painter_query_reset_list(c) {
        c.g[V0][0] = v;
    }
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// WorldPainterQuery_ResetList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_query_reset_list(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c03a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_query_reset_list)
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
        if let Some(v) = world_painter_query_reset_list(c) {
            c.g[V0][0] = v;
        }
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002c_03a8,
    a_world_painter_query_reset_list,
    "WorldPainterQuery_ResetList",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world_painter::{WorldPainterQuery, WpMix};

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpainterquery`).
    const GATE: u32 = DATA + 0x3c30;
    const MAGIC: u32 = 0x5e26_0011;

    /// Private fixture range: `0x1d4_0000 .. 0x1d8_0000` (within RAM, below the stack).
    const FIX: u32 = 0x1d4_0000;
    const RESULT: u32 = FIX;
    const NODES: u32 = FIX + 0x1000;
    const DATA_OBJS: u32 = FIX + 0x5000;
    const NODE_STRIDE: u32 = 0x100;
    const DATA_STRIDE: u32 = 0x100;

    /// `-99999.0f`, the value seeded at the gp-relative reset literal.
    const NEG_99999_BITS: u32 = 0xc7c3_4f80;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002c_03a8, 0);
        c.pc = 0x002c_03a8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        let hi = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        };
        c.g[GP][0] = hi | GAME_GP as u64;
        r
    }

    fn new_world_painter_query_reset_list(c: &mut Cpu) {
        a_world_painter_query_reset_list(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: empty list (head word zero: no literal load, no store, v0 left untouched),
    // one node (single store, next zero), two to five nodes (loop back edges, last link zero),
    // reordered destination objects, live destination objects with a stale block (odd groups
    // of eight seeds), and a final data pointer with the KSEG0 high bit set
    // (sign-extended v0 leftover, address low word used for the store); each query is a live
    // typed object with a stale block on about half of the seeds. Not reached: the old
    // cycle-driven event check at the loop back edge (the fixture never makes an event due).

    #[test]
    fn world_painter_query_reset_list_boundary() {
        fakes::boundary_mapped(
            new_world_painter_query_reset_list,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed);
                put32(c, GAME_GP.wrapping_sub(GP_TRAVEL_RESET), NEG_99999_BITS);
                fill(c, &mut r, NODES, 0x4800 / 4);
                let count: u32 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 3,
                    _ => 2,
                };
                for i in 0..count {
                    let node = NODES + i * NODE_STRIDE;
                    let data_idx = (i + (seed / 8)) % 8;
                    let mut data = DATA_OBJS + data_idx * DATA_STRIDE;
                    if seed % 8 == 7 && i + 1 == count {
                        data |= 0x8000_0000;
                    }
                    put32(c, node + QUERY_DATA, data);
                    // Odd groups of seeds: the data is a live object whose block holds another
                    // word.
                    if (seed / 8) % 2 == 1 && data & 0x8000_0000 == 0 {
                        c.object::<WpMix>(data);
                        put32(c, data, r.next_u32());
                    }
                    let next = if i + 1 == count {
                        0
                    } else {
                        node + NODE_STRIDE
                    };
                    put32(c, node + QUERY_NEXT, next);
                }
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_QUERY_LIST_HEAD),
                    if count == 0 { 0 } else { NODES },
                );
                // The queries are typed in the game.
                for i in 0..count {
                    maybe_stale::<WorldPainterQuery>(c, &mut r, NODES + i * NODE_STRIDE);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}

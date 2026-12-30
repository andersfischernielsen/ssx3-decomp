//! PATH, the interactive music library: a track's event queue and the choice
//! of the current path map.

use crate::abi::{ret, set_ret};
use crate::guest::Addr;
use ssx3_ee_rt::{Cpu, funcs::GuestFn};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// PATH_QueueAppend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_append_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d0b18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_append_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let slot = append_event(c, x0, x1);
        set_ret(c, slot);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SelectMap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_select_map(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_select_map)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let id = select_map(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, id);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_0b18, a_append_event, "PATH_QueueAppend"),
    (0x003d_5450, a_select_map, "PATH_SelectMap"),
];

/// The queue header. Bits 16 to 21 are the index of the next free slot.
const QUEUE_HEADER: u32 = 0xc;
const QUEUE_SLOTS: u32 = 0x10;
const SLOT_COUNT: u32 = 64;
const SLOT_SIZE: u32 = 16;
const INDEX_SHIFT: u32 = 16;
const INDEX_MASK: u32 = SLOT_COUNT - 1;

const CURRENT_MAP: u32 = 0x0044_f420;
/// The id of the current map, [`NO_MAP`], or 0 after the selection was cleared
/// (the next [`select_map`] turns that into [`NO_MAP`]).
const CURRENT_ID: u32 = 0x0044_f430;
const MAPS: u32 = 0x0051_7610;
const MAP_COUNT: u64 = 4;
const MAP_SIZE: u32 = 0x928;
const MAP_ID: u32 = 0x30;
const MAP_LOADED: u32 = 0x34;
/// The id when no map is current. As an index, it asks for the current id
/// without changing it.
const NO_MAP: u64 = u64::MAX;

/// Copy a 16-byte event into the ring and return its slot. The header moves on
/// before the event is read, and the event is read whole before the slot is
/// written, so an event overlapping either is copied as it is at that point.
fn append_event(c: &mut Cpu, queue: u32, event: u32) -> u32 {
    let header = c.lw(queue.wrapping_add(QUEUE_HEADER)) as u32;
    let index = (header >> INDEX_SHIFT) & INDEX_MASK;
    let next = (index + 1) & INDEX_MASK;
    let moved = (header & !(INDEX_MASK << INDEX_SHIFT)) | (next << INDEX_SHIFT);
    c.sw(queue.wrapping_add(QUEUE_HEADER), moved as u64);

    let slot = queue
        .wrapping_add(QUEUE_SLOTS)
        .wrapping_add(index * SLOT_SIZE);
    let low = Addr(event).read_u64_unaligned(c);
    let high = Addr(event).off(8).read_u64_unaligned(c);
    Addr(slot).write_u64_unaligned(c, low);
    Addr(slot).off(8).write_u64_unaligned(c, high);
    slot
}

/// Make map `index` current if it is loaded, else clear the selection. Returns
/// the current id. `index` is a whole register: only a 64-bit -1 is
/// [`NO_MAP`], and any other value past the last map clears.
fn select_map(c: &mut Cpu, index: u64) -> u32 {
    if c.lw(CURRENT_ID) == 0 {
        c.sw(CURRENT_ID, NO_MAP);
    }
    if index < MAP_COUNT {
        let map = MAPS + index as u32 * MAP_SIZE;
        if c.lw(map + MAP_LOADED) != 0 {
            let id = c.lw(map + MAP_ID);
            c.sw(CURRENT_MAP, map as u64);
            c.sw(CURRENT_ID, id);
            return id as u32;
        }
    }
    if index != NO_MAP {
        c.sw(CURRENT_ID, 0);
    }
    c.lw(CURRENT_ID) as u32
}

fn a_append_event(c: &mut Cpu) {
    adapt(c, e_append_event)
}

fn e_append_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(append_event(c, a.w(0), a.w(1))))
}

fn a_select_map(c: &mut Cpu) {
    adapt(c, e_select_map)
}

fn e_select_map(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(select_map(c, a.d(0))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA, Rng, fakes, fill, require_paths};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};

    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Compare both bodies over `seeds` fixtures. The old one must take every
    /// path in `paths`, named by its cycle cost.
    fn compare(
        entry: u32,
        typed: fn(&mut Cpu),
        seeds: u32,
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(seeds, &setup);
    }

    // Every source misalignment, for a source clear of the queue, over the
    // header, across the start of the slot and inside it, at the first, second
    // and last two indices, with the slots on and off doubleword alignment.
    #[test]
    fn append_event_boundary() {
        compare(
            0x003d_0b18,
            |c| {
                a_append_event(c);
                journal(c)
            },
            256,
            &|c, r, seed| {
                let queue = DATA + 0x100 + seed / 128 * 4;
                let index = [0, 1, 62, 63][seed as usize / 32 % 4];
                let slot = queue + 0x10 + 16 * index;
                let source = [DATA + 0x800, queue + 4, slot - 8, slot][seed as usize / 8 % 4];
                fill(c, r, DATA, 0x1000 / 4);
                let header = (r.next_u32() & 0xffc0_ffff) | (index << 16);
                c.bus.write32(queue + 0xc, header);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | queue as u64;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | (source + seed % 8) as u64;
            },
        );
    }

    // Indices on both sides of the limit and of -1, and ones that are valid or
    // -1 in the low word only. The maps beside a valid index are loaded when its
    // own is not. For the others all are alike, with a fifth record that shows
    // an index read past the last map.
    #[test]
    fn select_map_boundary() {
        const INDICES: [u64; 10] = [
            0,
            1,
            2,
            3,
            4,
            u64::MAX,
            u64::MAX - 1,
            0xffff_ffff,
            1 << 32,
            0xffff_ffff_0000_0002,
        ];
        compare(
            0x003d_5450,
            |c| {
                a_select_map(c);
                journal(c)
            },
            90,
            &|c, r, seed| {
                let current = [0, u32::MAX, 0x8000_0007][seed as usize / 10 % 3];
                let loaded = [0, 1, 0x8000_0000][seed as usize / 30];
                fill(c, r, 0x0051_7610, 5 * 0x928 / 4);
                let index = INDICES[seed as usize % 10];
                for map in 0..5 {
                    let beside = index < 4 && index != map as u64;
                    let flag = if beside { (loaded == 0) as u32 } else { loaded };
                    c.bus.write32(0x0051_7610 + map * 0x928 + 0x34, flag);
                }
                c.bus.write32(0x0044_f420, r.next_u32());
                c.bus.write32(0x0044_f430, current);
                c.g[A0][0] = index;
            },
        );
    }
}

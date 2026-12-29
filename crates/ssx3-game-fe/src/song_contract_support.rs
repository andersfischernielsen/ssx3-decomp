//! PATH event/map contracts and cSongInstance::SetLowPass.
//!
//! Complete-body audit: PATH_PostEvent (0x3d16f0..0x3d1940) never reads
//! or kills incoming a3. It forwards it through PATH_SelectMap (0x3d5450),
//! PATHI_copyevent (0x3d2068), and PATH_PlatGetTimeMs (0x2af370), including
//! preceding callees' clobbers. Its a2 is first killed by lw at 0x3d1800;
//! a1 is first killed by sll at 0x3d16fc, then by lui at 0x3d1810.
//! The epilogue consumes no argument lanes. Ghidra infers (uint, short).
//! Independent probes in target/gate/native/n12/path-concrete-argreads.tsv
//! establish no incoming a3 reads in all three concrete descendants. There
//! is no later local reader, so this incoming-a3 contract is closed.
//!
//! PATH_AddMap (0x3d2350..0x3d25ec), inferred (int*), has no local incoming
//! a2/a3 consumption. Optional PATH_Init (0x3d2290) receives both unchanged.
//! The first a2 kill is li at 0x3d2440 before memset (0x416210); a3 survives
//! memset and PATH_FindMap (0x3d4bb0), and is first killed by lw at 0x3d2474.
//! The latter's continuation uses freshly loaded map/data pointers, not entry
//! lanes. Busy exits only restore; header/no-slot exits clear the two globals
//! then restore. The same probes establish Init a2/a3 and FindMap a3 no-read.
//! Installed memset is ssx3_game_libc::mem::{a_memset, memset}: its
//! adapter takes only a0/a1/a2, its complete typed body consumes only those
//! values, makes no calls, and leaves a3 untouched. FindMap then ignores that
//! surviving a3. Thus both incoming-lane contracts are closed, without using
//! recovered arity as evidence or reading another unlisted legacy body.
//!
//! Additional integer-lane probes justify dropping dead event-data/queue ABI
//! residue: SelectMap/FindMap consume a0, not a1-a3/t0-t3; Init/GetTimeMs
//! consume none of a0-t3; copyevent consumes a0, not a1-a3/t0/t1. Its scanner
//! READs for t2/t3 are conservatively retained, in full, at that boundary.
//! Event data and queue addresses stay Rust values; no no-call exit publishes
//! historical argument-register temporaries. Tests journal consumed or still
//! opaque external inputs, never post-return caller-saved register residue.
//!
//! SongInstance_SetVolume (0x2b2160..0x2b21dc) is SetLowPass: clamps to
//! 0..65535, caches at song+0x44, calls SNDSTRM_SetLowpass (0x3b80a0).
//! Contrary to Ghidra's inferred int parameter, the two signed comparisons
//! at 0x2b2178/0x2b2188 read all 64 bits of a1. Neither a2 nor a3 is read
//! or killed anywhere locally. They survive Lock -> GetStreamHandle ->
//! optional SetLowpass -> Unlock; the continuation only restores. The
//! stream-handle descendants are independently scanner-no for both lanes.
//! The native ssx3-game-sys::sndstrm::set_lowpass reads only id/cutoff and
//! its first gcall kills a2/a3 before the stream query. audio_lock_support's
//! header and target/gate/native/n12/audio_lock_support/abi-proof.tsv prove
//! Lock/Unlock's actual callbacks are void(void), with no continuation input
//! consumers; both lock boundaries pass. This closes SetLowPass a2/a3 across
//! both the valid-stream chain and the invalid-stream Unlock continuation.
//!
//! Native code omits private frames, saved registers, and cycle accounting.
//! Live PATH layouts remain in RAM, with reads/stores kept across callbacks
//! and aliases. Opaque lanes exist only at legacy call boundaries.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const PATH_ENABLED: u32 = 0x0044_f42c;
const PATH_BUSY: u32 = 0x0044_f430;
const CURRENT_MAP: u32 = 0x0044_f420;
const MAPS: u32 = 0x0051_7610;
const MAP_SIZE: u32 = 0x928;
const MAP_FLAGS: u32 = 0x30;
const MAP_DATA: u32 = 0x34;
const MAP_EVENT_INDEX: u32 = 0x40;
const MAP_EVENTS: u32 = 0xdc;
const MAP_EVENT_COUNT: u32 = 0x91c;
const DATA_EVENT_COUNT: u32 = 0xf;
const DATA_KIND: u32 = 0xc;
const DATA_NODE_COUNT: u32 = 0xd;
const DATA_VARIABLE_COUNT: u32 = 0x10;
const DATA_TRACK_COUNT: u32 = 0x12;
const DATA_TRACK_INDEX: u32 = 0x20;
const MAP_TRACK_INDEX: u32 = 0x38;
const MAP_TRACK_DATA: u32 = 0x3c;
const MAP_EVENT_DATA: u32 = 0x44;
const MAP_VARIABLE_INDEX: u32 = 0x48;
const MAP_NODE_INDEX: u32 = 0x4c;
const MAP_NODE_DATA: u32 = 0x50;
const MAP_EXTRA_DATA: u32 = 0x54;
const MAP_DEFAULT_PERIOD: u32 = 0xc;
const MAP_DEFAULT_RETRIES: u32 = 0x10;
const MAP_DEFAULT_TIMEOUT: u32 = 0x14;
const MAP_DEFAULT_ENABLED: u32 = 0x18;
const MAP_QUEUE_LAST: u32 = 0x118;
const EVENT_FLAGS: u32 = 0xc;
const EVENT_TIME: u32 = 0;
const EVENT_START_TIME: u32 = 8;
const SELECT_MAP: u32 = 0x003d_5450;
const COPY_EVENT: u32 = 0x003d_2068;
const GET_TIME_MS: u32 = 0x002a_f370;
const PATH_INIT: u32 = 0x003d_2290;
const FIND_MAP: u32 = 0x003d_4bb0;
const MEMSET: u32 = 0x0041_6210;
const SONG_LOW_PASS: u32 = 0x44;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SONG_GET_STREAM: u32 = 0x002b_2488;
const STREAM_SET_LOW_PASS: u32 = 0x003b_80a0;
const ERR_UNAVAILABLE: u64 = (-18i64) as u64;
const ERR_EVENT: u64 = (-13i64) as u64;
const ERR_NO_TARGET: u64 = (-8i64) as u64;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn post_event(c: &mut Cpu, channels: u32, event: i16) -> Result<u64, Unwound> {
    if c.lbu(PATH_ENABLED) == 0 || c.lw(PATH_BUSY) != 0 {
        return Ok(ERR_UNAVAILABLE);
    }
    if legacy_call(c, SELECT_MAP, &[u64::MAX])? == 0 {
        return Ok(ERR_UNAVAILABLE);
    }
    let category = 0x0100_0000u32.wrapping_shl(((event as u16 & 0xf00) >> 8) as u32);
    let event = event as u8 as u32;
    let mut result = 0;
    for source_index in 0..4 {
        let source = MAPS + source_index * MAP_SIZE;
        if c.lw(source + MAP_DATA) == 0 {
            continue;
        }
        let flags = c.lw(source + MAP_FLAGS) as u32;
        if flags & category == 0
            || flags & 0x0f00_0000 & channels == 0
            || flags & 0xf000_0000 & channels == 0
        {
            continue;
        }
        if legacy_call(c, SELECT_MAP, &[u64::from(source_index)])? == 0 {
            continue;
        }
        let selected = c.lw(CURRENT_MAP);
        let data = c.lw(field(selected, MAP_DATA));
        if event >= c.lbu(field(data, DATA_EVENT_COUNT)) as u32 {
            result = ERR_EVENT;
            break;
        }
        let indices = c.lw(field(selected, MAP_EVENT_INDEX));
        let offset = (c.lh(field(indices, event * 2)) as u32).wrapping_mul(4);
        let entry = sx((data as u32).wrapping_add(offset));
        if c.lw(field(entry, EVENT_FLAGS)) & 0x2000_0000 != 0 {
            continue;
        }
        let copy = legacy_call(c, COPY_EVENT, &[entry])?;
        // copyevent may change source flags or any destination's live state.
        let group = c.lw(source + MAP_FLAGS) as u32 & 0xff00_0000;
        let mut queued = ERR_NO_TARGET;
        let mut full = false;
        for destination_index in 0..4 {
            let destination = MAPS + destination_index * MAP_SIZE;
            if c.lw(destination + MAP_DATA) == 0
                || c.lw(destination + MAP_FLAGS) as u32 & group != group
            {
                continue;
            }
            let count = c.lw(destination + MAP_EVENT_COUNT);
            if (count as i64) >= 16 {
                result = ERR_EVENT;
                full = true;
                break;
            }
            queued = 0;
            let now = legacy_call(c, GET_TIME_MS, &[])?;
            c.sw(field(copy, EVENT_TIME), now);
            c.sw(field(copy, EVENT_START_TIME), now);
            let slot = (count as u32).wrapping_mul(4);
            let queue_slot = destination.wrapping_add(MAP_EVENTS).wrapping_add(slot);
            c.sw(queue_slot, copy);
            c.sw(
                destination + MAP_EVENT_COUNT,
                sx((count as u32).wrapping_add(1)),
            );
        }
        if !full {
            result = queued;
        }
    }
    c.sw(PATH_BUSY, 0);
    c.sw(CURRENT_MAP, 0);
    Ok(result)
}

fn initialize_sections(c: &mut Cpu) {
    let selected = c.lw(CURRENT_MAP);
    let data = c.lw(field(selected, MAP_DATA));
    let tracks = field(data, DATA_TRACK_INDEX);
    c.sw(field(selected, MAP_TRACK_INDEX), sx(tracks));
    let track_count = c.lhu(field(data, DATA_TRACK_COUNT)) as u32;
    c.sw(
        field(selected, MAP_TRACK_DATA),
        sx(tracks.wrapping_add(track_count * 2)),
    );
    // Every count is read again after the preceding compatibility store:
    // a selected map can overlap its input file.
    let track_count = c.lhu(field(data, DATA_TRACK_COUNT)) as u32;
    let last_track = tracks.wrapping_add(track_count * 2).wrapping_sub(2);
    let track = (data as u32).wrapping_add((c.lh(last_track) as u32).wrapping_mul(4));
    let track_bytes = (c.lw(track.wrapping_add(4)) as u32 >> 10) & 0x7c;
    let events = track.wrapping_add(track_bytes).wrapping_add(0x13) & !3;
    c.sw(field(selected, MAP_EVENT_INDEX), sx(events));
    let event_count = c.lbu(field(data, DATA_EVENT_COUNT)) as u32;
    c.sw(
        field(selected, MAP_EVENT_DATA),
        sx(events.wrapping_add(event_count * 2).wrapping_add(3) & !3),
    );
    let event_count = c.lbu(field(data, DATA_EVENT_COUNT)) as u32;
    let last_event = events.wrapping_add(event_count * 2).wrapping_sub(2);
    let event = (data as u32).wrapping_add((c.lh(last_event) as u32).wrapping_mul(4));
    let event_bytes = (c.lhu(event.wrapping_add(0xe)) as u32 & 0x3f) * 16 + 16;
    let variables = event.wrapping_add(event_bytes).wrapping_add(3) & !3;
    c.sw(field(selected, MAP_VARIABLE_INDEX), sx(variables));
    let variable_count = c.lbu(field(data, DATA_VARIABLE_COUNT)) as u32;
    let nodes_offset = c.lw(variables.wrapping_add(variable_count * 4)) as u32;
    let nodes = (data as u32).wrapping_add(nodes_offset.wrapping_mul(4));
    c.sw(field(selected, MAP_NODE_INDEX), sx(nodes));
    let node_count = c.lbu(field(data, DATA_NODE_COUNT)) as u32;
    c.sw(
        field(selected, MAP_NODE_DATA),
        sx(nodes.wrapping_add(node_count * 4).wrapping_add(4)),
    );
    let node_count = c.lbu(field(data, DATA_NODE_COUNT)) as u32;
    let extra_offset = c.lw(nodes.wrapping_add(node_count * 4)) as u32;
    c.sw(
        field(selected, MAP_EXTRA_DATA),
        sx((data as u32).wrapping_add(extra_offset.wrapping_mul(4))),
    );
    for index in 0..16 {
        c.sw(field(selected, MAP_QUEUE_LAST - index * 4), 0);
    }
    // Clearing an alias of CURRENT_MAP can replace the defaults' owner.
    let current = c.lw(CURRENT_MAP);
    c.sw(field(current, MAP_DEFAULT_PERIOD), 50);
    c.sw(field(current, MAP_DEFAULT_ENABLED), 1);
    c.sw(field(current, MAP_DEFAULT_RETRIES), 10);
    c.sw(field(current, MAP_DEFAULT_TIMEOUT), 1000);
}

pub fn add_map(c: &mut Cpu, file: u64) -> Result<u64, Unwound> {
    if c.lbu(PATH_ENABLED) == 0 {
        legacy_call(c, PATH_INIT, &[])?;
    }
    if c.lw(PATH_BUSY) != 0 {
        return Ok(ERR_UNAVAILABLE);
    }
    let kind = c.lbu(field(file, DATA_KIND)) as u32;
    let mut free = None;
    let mut same_kind = 0u32;
    for index in 0..4 {
        let data = c.lw(MAPS + index * MAP_SIZE + MAP_DATA);
        if data == 0 {
            if free.is_none() {
                free = Some(index);
            }
        } else if c.lbu(field(data, DATA_KIND)) as u32 == kind {
            same_kind += 1;
        }
    }
    let mut result = u64::MAX;
    if let Some(index) = free
        && c.lw(file as u32) == 0x5046_4478
        && c.lbu(field(file, 4)) == 4
    {
        let map = MAPS + index * MAP_SIZE;
        legacy_call(c, MEMSET, &[sx(map), 0, u64::from(MAP_SIZE)])?;
        let flags = 0x1000_0000u32.wrapping_shl(same_kind) | 0x0100_0000u32.wrapping_shl(kind & 31);
        c.sw(map + MAP_DATA, file);
        c.sw(map + MAP_FLAGS, sx(flags));
        legacy_call(c, FIND_MAP, &[sx(flags)])?;
        initialize_sections(c);
        result = u64::from(kind);
    }
    c.sw(PATH_BUSY, 0);
    c.sw(CURRENT_MAP, 0);
    Ok(result)
}

pub fn set_low_pass(c: &mut Cpu, song: u64, cutoff: u64) -> Flow {
    let bounded = (cutoff as i64).clamp(0, 0xffff) as u64;
    if bounded == c.lw(field(song, SONG_LOW_PASS)) {
        return Ok(());
    }
    // Lock sees the original argument, not its clamped replacement.
    legacy_call(c, SND_LOCK, &[song, cutoff])?;
    let stream = legacy_call(c, SONG_GET_STREAM, &[song])?;
    if (stream as i64) >= 0 {
        c.sw(field(song, SONG_LOW_PASS), bounded);
        legacy_call(c, STREAM_SET_LOW_PASS, &[stream, bounded])?;
        legacy_call(c, SND_UNLOCK, &[])?;
    } else {
        // Even the negative branch's delay slot forwards the wide handle.
        legacy_call(c, SND_UNLOCK, &[stream])?;
    }
    Ok(())
}

fn post_event_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let channels = abi::arg(c, 0);
    let event = abi::arg(c, 1) as i16;
    if let Ok(result) = post_event(c, channels, event) {
        c.g[V0][0] = result;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn add_map_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let file = abi::arg64(c, 0);
    if let Ok(result) = add_map(c, file) {
        c.g[V0][0] = result;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn set_low_pass_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let song = abi::arg64(c, 0);
    let cutoff = abi::arg64(c, 1);
    if set_low_pass(c, song, cutoff).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// SongInstance_SetLowPass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_low_pass_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2160;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_low_pass_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let song = ssx3_ee_rt::cpu::sx(x0);
        let cutoff = ssx3_ee_rt::cpu::sx(x1);
        if set_low_pass(c, song, cutoff).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_16f0, post_event_adapter, "PATH_PostEvent"),
    (0x003d_2350, add_map_adapter, "PATH_AddMap"),
    (0x002b_2160, set_low_pass_adapter, "SongInstance_SetLowPass"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f0a8;
    const MAGIC: u32 = 0x6e12_0019;
    const BASE: u32 = DATA + 0x180000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const CASE: u32 = BASE + 8;
    const MUTATE: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const RESULT: u32 = BASE + 24;
    const UNWIND_PC: u32 = BASE + 32;
    const JOURNAL: u32 = BASE + 0x1000;
    const SOURCE_DATA: u32 = BASE + 0x4000;
    const EVENT_INDEX: u32 = BASE + 0x5000;
    const COPIED_EVENT: u32 = BASE + 0x6000;
    const FILE: u32 = BASE + 0x8000;
    const OTHER_FILE: u32 = BASE + 0x9000;
    const SELECTED_MAP: u32 = BASE + 0xb000;
    const SELECTED_FILE: u32 = BASE + 0xd000;
    const ALIAS_FILE: u32 = BASE + 0x11000;
    const FIXTURE_FILE: u32 = BASE + 0x40;
    const FIXTURE_SELECTED: u32 = BASE + 0x44;
    const FIXTURE_DATA: u32 = BASE + 0x48;
    const SONG: u32 = BASE + 0x16000;
    const STREAM_RESULT: u32 = BASE + 0x50;
    const FIXTURE_CUTOFF: u32 = BASE + 0x58;
    const EXPECTED_LOW_PASS: u32 = BASE + 0x60;

    fn wide(seed: u32, value: u32) -> u64 {
        u64::from(value) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][(seed % 3) as usize]
    }

    fn input_mask(target: u32) -> u8 {
        match target {
            SELECT_MAP | FIND_MAP => 0b0000_0001,
            COPY_EVENT => 0b1100_0001,
            GET_TIME_MS | PATH_INIT => 0,
            MEMSET => 0b0000_0111,
            _ => 0xff,
        }
    }

    fn map_inputs(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        let consumed = input_mask(target);
        let mut observed = *call;
        for index in 0..4 {
            if consumed & (1 << index) == 0 {
                observed[index + 1] = 0;
            }
        }
        if target == MEMSET {
            observed[5] = 0;
            observed[6] = 0;
        }
        // Generated entry tracing precedes the gated fake. Normalize those
        // records by the same proven contract as the fake's own journal.
        fakes::Map::As(observed)
    }

    fn record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
        let arguments = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let consumed = input_mask(target);
        let observed = std::array::from_fn::<_, 8, _>(|index| {
            if consumed & (1 << index) != 0 {
                arguments[index]
            } else {
                0
            }
        });
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 64, "bounded song-contract journal");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        let mut hash = u64::from(target) ^ u64::from(index) << 32;
        for (i, &argument) in observed.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
            hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 7));
        }
        for i in 0..4 {
            let bits = if target == MEMSET { 0 } else { c.f[12 + i] };
            c.bus.write32(at + 0x48 + i as u32 * 4, bits);
            hash = fakes::mix(hash ^ u64::from(bits));
            c.f[12 + i] = bits;
        }
        // The general call log also sees only the established inputs.
        // Ignored lanes must affect neither the answer nor the clobbers.
        for (i, &argument) in observed.iter().enumerate() {
            c.g[A0 + i][0] = argument;
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(hash ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
        }
        c.g[V0][0] = hash;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (arguments, index)
    }

    macro_rules! gated_fake {
        ($fake:ident, $previous:ident, $target:expr, $old:path, $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous);
                }
                let (arguments, index) = record(c, $target);
                ($body)(c, arguments, index);
            }
        };
    }

    gated_fake!(
        fake_select,
        PREV_SELECT,
        SELECT_MAP,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let case = c.bus.read32(CASE);
            c.g[V0][0] = if arguments[0] == u64::MAX {
                u64::from(case != 2)
            } else {
                assert!(arguments[0] < 4);
                c.bus
                    .write32(CURRENT_MAP, MAPS + arguments[0] as u32 * MAP_SIZE);
                u64::from(case != 7)
            };
            if c.bus.read32(MUTATE) != 0 && arguments[0] != u64::MAX {
                c.bus.write32(PATH_BUSY, 99);
            }
        }
    );

    gated_fake!(
        fake_lock,
        PREV_LOCK,
        SND_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0] as u32, SONG);
            assert_eq!(arguments[1], c.bus.read64(FIXTURE_CUTOFF));
            if c.bus.read32(MUTATE) != 0 {
                // The old method does not recheck its cached cutoff after
                // either callback, even when it becomes the requested value.
                c.bus.write32(SONG + SONG_LOW_PASS, 0x1234);
            }
        }
    );

    gated_fake!(
        fake_get_stream,
        PREV_GET_STREAM,
        SONG_GET_STREAM,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0] as u32, SONG);
            if c.bus.read32(MUTATE) != 0 {
                let expected = c.bus.read32(EXPECTED_LOW_PASS);
                c.bus.write32(SONG + SONG_LOW_PASS, expected);
            }
            c.g[V0][0] = c.bus.read64(STREAM_RESULT);
        }
    );

    gated_fake!(
        fake_set_low_pass,
        PREV_SET_LOW_PASS,
        STREAM_SET_LOW_PASS,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], c.bus.read64(STREAM_RESULT));
            assert_eq!(arguments[1], u64::from(c.bus.read32(EXPECTED_LOW_PASS)));
            // The cache store must already be visible to this consumer.
            assert_eq!(c.bus.read32(SONG + SONG_LOW_PASS) as u64, arguments[1]);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(SONG + SONG_LOW_PASS, 0x5678);
            }
        }
    );

    gated_fake!(
        fake_unlock,
        PREV_UNLOCK,
        SND_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, _arguments: [u64; 8], _index: u32| {
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(SONG + SONG_LOW_PASS, 0x9abc);
            }
        }
    );

    gated_fake!(
        fake_init,
        PREV_INIT,
        PATH_INIT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, _arguments: [u64; 8], _index: u32| {
            c.bus.write8(PATH_ENABLED, 1);
            if c.bus.read32(MUTATE) != 0 {
                let file = c.bus.read32(FIXTURE_FILE);
                c.bus.write8(file + DATA_KIND, 3);
                let busy = u32::from(c.bus.read32(CASE) == 1);
                c.bus.write32(PATH_BUSY, busy);
            }
        }
    );

    gated_fake!(
        fake_memset,
        PREV_MEMSET,
        MEMSET,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[1], 0);
            assert_eq!(arguments[2], u64::from(MAP_SIZE));
            for offset in 0..MAP_SIZE {
                c.bus.write8(arguments[0] as u32 + offset, 0);
            }
            if c.bus.read32(MUTATE) != 0 {
                let file = c.bus.read32(FIXTURE_FILE);
                // Kind was captured before memset; section headers are live
                // only after FindMap selects the actual map.
                c.bus.write8(file + DATA_KIND, 7);
                c.bus.write32(PATH_BUSY, 77);
                c.bus.write32(CURRENT_MAP, 0x1234);
            }
        }
    );

    gated_fake!(
        fake_find,
        PREV_FIND,
        FIND_MAP,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let case = c.bus.read32(CASE);
            let index = if case == 8 { 2 } else { 0 };
            assert_eq!(
                arguments[0],
                sx(c.bus.read32(MAPS + index * MAP_SIZE + MAP_FLAGS))
            );
            let selected = c.bus.read32(FIXTURE_SELECTED);
            let data = c.bus.read32(FIXTURE_DATA);
            c.bus.write32(CURRENT_MAP, selected);
            c.bus.write32(selected + MAP_DATA, data);
            if c.bus.read32(MUTATE) != 0 && case != 15 {
                // These must be read from the selected file, not the input.
                c.bus.write16(data + DATA_TRACK_COUNT, 2);
                c.bus.write8(data + DATA_EVENT_COUNT, 2);
            }
        }
    );

    gated_fake!(
        fake_copy,
        PREV_COPY,
        COPY_EVENT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], sx(SOURCE_DATA + 0x100));
            let case = c.bus.read32(CASE);
            if case == 10 {
                for index in 0..4 {
                    c.bus.write32(MAPS + index * MAP_SIZE + MAP_DATA, 0);
                }
            }
            if c.bus.read32(MUTATE) != 0 {
                // The selected map is no longer needed, but group and
                // destination counts must be sampled after this callback.
                c.bus.write32(CURRENT_MAP, 0x1234);
                c.bus.write32(MAPS + MAP_EVENT_COUNT, 3);
                c.bus.write32(MAPS + MAP_FLAGS, 0x8100_0000);
            }
            c.g[V0][0] = match case {
                14 => wide(case, MAPS + MAP_FLAGS),
                15 => wide(case, MAPS + MAP_EVENT_COUNT),
                _ => wide(case, COPIED_EVENT),
            };
        }
    );

    gated_fake!(
        fake_time,
        PREV_TIME,
        GET_TIME_MS,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, _arguments: [u64; 8], index: u32| {
            if c.bus.read32(MUTATE) != 0 {
                // The in-progress count is cached; later destinations are live.
                c.bus.write32(MAPS + MAP_EVENT_COUNT, 12);
                c.bus.write32(MAPS + MAP_SIZE + MAP_FLAGS, 0x1100_0000);
            }
            c.g[V0][0] = 0x1234_5678_8000_0000 | u64::from(index);
        }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(MUTATE, (seed / 16) & 1);
        c.g[A2][0] = wide(seed, 0x8242_0000 ^ seed);
        c.g[A3][0] = wide(seed / 3, 0x8342_0000 ^ seed);
        macro_rules! hook {
            ($module:ident, $slot:ident, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)),
                    $fake,
                    &$previous,
                );
            };
        }
        hook!(s14, OVERRIDE_003D5450, fake_select, PREV_SELECT);
        hook!(s14, OVERRIDE_003D2068, fake_copy, PREV_COPY);
        hook!(s08, OVERRIDE_002AF370, fake_time, PREV_TIME);
        hook!(s14, OVERRIDE_003D2290, fake_init, PREV_INIT);
        hook!(s15, OVERRIDE_00416210, fake_memset, PREV_MEMSET);
        hook!(s14, OVERRIDE_003D4BB0, fake_find, PREV_FIND);
        hook!(s13, OVERRIDE_003B58A0, fake_lock, PREV_LOCK);
        hook!(s08, OVERRIDE_002B2488, fake_get_stream, PREV_GET_STREAM);
        hook!(s13, OVERRIDE_003B80A0, fake_set_low_pass, PREV_SET_LOW_PASS);
        hook!(s13, OVERRIDE_003B58D8, fake_unlock, PREV_UNLOCK);
    }

    fn finish(c: &mut Cpu, return_address: u32, returns_value: bool) {
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
            if returns_value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn new_post_event(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        post_event_adapter(c);
        finish(c, return_address, true);
    }

    fn event_fixture(c: &mut Cpu, seed: u32, case: u32) {
        setup(c, seed, 0x003d_16f0);
        c.bus.write32(CASE, case);
        c.g[A0][0] = wide(seed, u32::MAX);
        c.g[A1][0] = wide(seed / 3, if case == 12 { 0xabcd_8002 } else { 0xabcd_0002 });
        c.bus.write8(PATH_ENABLED, u8::from(case != 0));
        c.bus.write32(PATH_BUSY, u32::from(case == 1));
        c.bus.write32(CURRENT_MAP, 0x8765);
        c.bus.write8(
            SOURCE_DATA + DATA_EVENT_COUNT,
            if case == 8 { 2 } else { 3 },
        );
        c.bus.write16(EVENT_INDEX + 4, 0x40);
        c.bus.write32(
            SOURCE_DATA + 0x100 + EVENT_FLAGS,
            if case == 9 { 0x2000_0000 } else { 0 },
        );
        for index in 0..4 {
            let map = MAPS + index * MAP_SIZE;
            c.bus.write32(
                map + MAP_DATA,
                if case == 3 || (case != 13 && index != 0) {
                    0
                } else {
                    SOURCE_DATA
                },
            );
            c.bus.write32(map + MAP_EVENT_INDEX, EVENT_INDEX);
            c.bus.write32(
                map + MAP_FLAGS,
                match case {
                    4 => 0x1000_0000,
                    5 => 0x1000_0000,
                    6 => 0x0100_0000,
                    _ => 0x8100_0000,
                },
            );
            c.bus
                .write32(map + MAP_EVENT_COUNT, if case == 11 { 16 } else { index });
        }
        if case == 4 {
            c.g[A1][0] = wide(seed, 0xabcd_0102);
        } else if case == 5 {
            c.bus.write32(MAPS + MAP_FLAGS, 0x1000_0000);
            c.g[A1][0] = wide(seed, 0xabcd_0402);
        }
    }

    #[test]
    fn post_event_boundary() {
        // Disabled/busy, initial/per-map select failure, empty maps, every
        // filter, invalid/disabled event, no destinations/full queue, success,
        // four-by-four distribution, callback mutations, event aliases with
        // flags/count, consumed/opaque wide integer and f12-f15 forwarding.
        fakes::boundary_mapped(
            new_post_event,
            64,
            &|c, seed| {
                event_fixture(c, seed, seed % 16);
            },
            map_inputs,
            &[],
        );
        // The maximal four-source/four-destination trace has 25 calls.
        // Every call index unwinds once, without executing later stores.
        fakes::boundary_mapped(
            new_post_event,
            26,
            &|c, seed| {
                event_fixture(c, 13, 13);
                c.bus.write32(MUTATE, 0);
                c.bus.write32(UNWIND_AT, seed);
            },
            map_inputs,
            &[],
        );
    }

    fn new_add_map(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        add_map_adapter(c);
        finish(c, return_address, true);
    }

    fn write_file(c: &mut Cpu, file: u32, kind: u8) {
        c.bus.write32(file, 0x5046_4478);
        c.bus.write8(file + 4, 4);
        c.bus.write8(file + DATA_KIND, kind);
        c.bus.write8(file + DATA_NODE_COUNT, 1);
        c.bus.write8(file + DATA_EVENT_COUNT, 1);
        c.bus.write8(file + DATA_VARIABLE_COUNT, 1);
        c.bus.write16(file + DATA_TRACK_COUNT, 1);
        c.bus.write16(file + 0x20, 0x40);
        c.bus.write16(file + 0x22, 0x40);
        c.bus.write32(file + 0x104, 0x1000);
        // track+((flags >> 10) & 0x7c)+0x13 rounded down = +0x114.
        c.bus.write16(file + 0x114, 0x50);
        c.bus.write16(file + 0x116, 0x50);
        c.bus.write16(file + 0x14e, 2);
        c.bus.write32(file + 0x174, 0x80);
        c.bus.write32(file + 0x204, 0x90);
    }

    fn map_fixture(c: &mut Cpu, seed: u32, case: u32) {
        setup(c, seed, 0x003d_2350);
        c.bus.write32(CASE, case);
        c.bus.write8(PATH_ENABLED, u8::from(seed & 1 == 0));
        c.bus.write32(PATH_BUSY, u32::from(case == 1));
        c.bus.write32(CURRENT_MAP, 0x8765);
        let file = if case == 15 { ALIAS_FILE } else { FILE };
        let selected = match case {
            14 => CURRENT_MAP - MAP_QUEUE_LAST,
            15 => ALIAS_FILE - 0x28,
            _ => SELECTED_MAP,
        };
        let selected_data = if case == 15 {
            ALIAS_FILE
        } else {
            SELECTED_FILE
        };
        c.bus.write32(FIXTURE_FILE, file);
        c.bus.write32(FIXTURE_SELECTED, selected);
        c.bus.write32(FIXTURE_DATA, selected_data);
        c.g[A0][0] = wide(seed, file);
        write_file(c, file, (case % 9) as u8);
        write_file(c, OTHER_FILE, (case % 9) as u8);
        write_file(c, selected_data, (case % 9) as u8);
        for index in 0..4 {
            let occupied = case == 2
                || (case == 8 && index < 2)
                || (case == 9 && index > 0)
                || (case == 10 && index == 3);
            c.bus.write32(
                MAPS + index * MAP_SIZE + MAP_DATA,
                if occupied { OTHER_FILE } else { 0 },
            );
        }
        if case == 3 {
            c.bus.write32(file, 0x1234_5678);
        } else if case == 4 {
            c.bus.write8(file + 4, 3);
        } else if case == 10 {
            c.bus.write8(OTHER_FILE + DATA_KIND, 0xff);
        } else if case == 12 {
            // Signed halfword offsets can refer before the file pointer.
            c.bus.write16(selected_data + 0x20, 0xfff0);
            c.bus.write16(selected_data + 0x22, 0xfff0);
            c.bus.write32(selected_data - 0x3c, 0);
            c.bus.write16(selected_data - 0x30, 0xffe0);
            c.bus.write16(selected_data - 0x2e, 0xffe0);
            c.bus.write16(selected_data - 0x72, 0);
            c.bus.write32(selected_data - 0x6c, 0x80);
        } else if case == 13 {
            // The original still reads the preceding index for zero counts.
            c.bus.write16(selected_data + DATA_TRACK_COUNT, 0);
            c.bus.write16(selected_data + 0x1e, 0x40);
            c.bus.write8(selected_data + DATA_EVENT_COUNT, 0);
            c.bus.write16(selected_data + 0x112, 0x50);
            c.bus.write8(selected_data + DATA_VARIABLE_COUNT, 0);
            c.bus.write32(selected_data + 0x170, 0x80);
            c.bus.write8(selected_data + DATA_NODE_COUNT, 0);
            c.bus.write32(selected_data + 0x200, 0x90);
        } else if case == 15 {
            // +0x38/+0x3c overwrite input counts/table words. All computed
            // addresses remain in this writer's assigned fixture interval.
            c.bus.write16(ALIAS_FILE + DATA_TRACK_COUNT, 1);
        }
    }

    #[test]
    fn add_map_boundary() {
        // Initialized/init, post-init busy, no slots, bad magic/version,
        // first-free slots 0/2, same/different kind counts and wrapping flags,
        // redirected selected map/data, callbacks, input/header aliases,
        // clearing CURRENT_MAP itself, every call unwind, and wide opaque
        // integer/f12-f15 journals at the actual external boundaries.
        fakes::boundary(new_add_map, 64, &|c, seed| {
            map_fixture(c, seed, seed % 16);
            if seed >= 32 {
                c.bus.write32(UNWIND_AT, (seed / 16) - 2);
            }
        });
        fakes::boundary(new_add_map, 4, &|c, seed| {
            map_fixture(c, 7, 7);
            c.bus.write32(UNWIND_AT, seed);
        });
    }

    fn new_set_low_pass(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        set_low_pass_adapter(c);
        finish(c, return_address, false);
    }

    fn low_pass_fixture(c: &mut Cpu, seed: u32, case: u32) {
        setup(c, seed, 0x002b_2160);
        c.bus.write32(CASE, case);
        c.g[A0][0] = wide(seed, SONG);
        let cutoff = [
            0,
            1,
            0xffff,
            0x1_0000,
            u64::MAX,
            0x1_0000_0000,
            0x1234_5678_ffff_ffff,
            0xffff_ffff_0000_0001,
            0x8000_0000_0000_0000,
            0x1234,
            0xfffe,
            0x7fff_ffff_ffff_ffff,
        ][case as usize % 12];
        c.g[A1][0] = cutoff;
        c.bus.write64(FIXTURE_CUTOFF, cutoff);
        let bounded = (cutoff as i64).clamp(0, 0xffff) as u32;
        c.bus.write32(EXPECTED_LOW_PASS, bounded);
        c.bus.write32(
            SONG + SONG_LOW_PASS,
            if seed / 12 == 0 { bounded } else { bounded ^ 1 },
        );
        c.bus.write64(
            STREAM_RESULT,
            match seed / 12 % 6 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x1234_5678_ffff_ffff,
                3 => 0xffff_ffff_0000_0001,
                4 => 0x1_0000_0000,
                _ => 0x1234,
            },
        );
    }

    #[test]
    fn set_low_pass_boundary() {
        // All clamp edges including noncanonical high words, cache equal/
        // different, both signs of full-width handles, stores visible before
        // setter, callback mutation, all eight wide integer/f12-f15 lanes,
        // and every call unwind (also the shorter invalid-handle trace).
        fakes::boundary(new_set_low_pass, 72, &|c, seed| {
            low_pass_fixture(c, seed, seed % 12);
        });
        fakes::boundary(new_set_low_pass, 8, &|c, seed| {
            low_pass_fixture(c, if seed < 4 { 25 } else { 13 }, 1);
            c.bus.write32(UNWIND_AT, seed % 4);
        });
    }
}

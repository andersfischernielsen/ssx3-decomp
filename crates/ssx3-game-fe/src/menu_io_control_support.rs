//! Menu file loading and the movie player's live runtime bookkeeping.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::bolt_file::{self, slot_addr, totals_addr, with_bolt_slot, with_bolt_totals};

/// The cache's words as the fixtures address them (`tBoltFile` and the totals).
#[cfg(test)]
mod bolt {
    pub const BANK_BYTES: u32 = 0x12000;
    pub const SLOT_BYTES: u32 = 0x120;
    pub const STATE: u32 = 0;
    pub const NAME: u32 = 4;
    pub const DATA: u32 = 0x104;
    pub const PENDING: u32 = 0x10c;
    pub const SIZE: u32 = 0x118;
    pub const USED: u32 = 0xb4000;
}

const FILE_SIZE: u32 = 0x0031_7f60;
const ENSURE_BUDGET: u32 = 0x0019_d578;
const EVICT_BYTES: u32 = 0x0019_d738;
const ALLOCATE: u32 = 0x0031_7e30;
const ALLOCATION_NAME: u64 = 0x0046_09f0;
const ALLOCATION_FLAGS: u64 = 0x6000_0000;
const ALLOCATION_MUTEX: u64 = 0x0053_8b00;
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const ASYNC_LOAD: u32 = 0x003d_f748;
const SYNC_LOAD: u32 = 0x003e_1bb8;
const PLAYER_AUDIO: u32 = 0;
const PLAYER_TIMER: u32 = 0x5c;
const AUDIO_STREAM: u32 = 0x0c;
const TIMER_LAST: u32 = 0;
const TIMER_ACCUMULATED: u32 = 8;
const TIMER_RATE: u32 = 0x10;
const TIMER_TICKS: u32 = 0x003e_4e98;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SND_SET_PITCH: u32 = 0x003b_7fb8;
const FRAME_LINK: u32 = 8;
const FRAME_REFERENCES: u32 = 0x10;
const CODEC_FREE_FRAMES: u32 = 0x20;
const LINK_NEXT: u32 = 0;
const LINK_PREVIOUS: u32 = 4;
const UNLINKED: u64 = 11;

// The installed FileSize owner kills incoming a3 in its first gcall, before
// any possible error return. Later untyped budget/eviction callees retain the
// actual preceding callee's residue; it is not an extra input to LoadSlot.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `BoltFile_LoadSlot(cache, bank, index)` (0x19d8b8): starts loading the slot's file (its name,
/// guest bytes at `slot + 4`, by pointer): the size (`FileSize`), room in the budget
/// (`EnsureBudget`), a block (allocated, the slot's data word set to each answer's low word; while
/// the whole answer is null the allocation mutex is passed and bytes evicted), the byte total
/// raised by the size, the size stored; then an asynchronous slot (its async flag, read before the
/// size store) goes loading (state 2) with the handle the async loader (0x3df748) answers and one
/// more load thread, a synchronous one is read at once (0x3e1bb8) and is loaded (state 1). The slot and
/// the totals go through `ssx3_game_base::bolt_file`; the data word handed to the loaders is the
/// slot's, read back after the size store.
pub fn bolt_file_load_slot(c: &mut Cpu, cache: u64, bank: u64, index: u32) -> Flow {
    let base = cache as u32;
    let slot = slot_addr(base, bank as u32, index);
    let totals = totals_addr(base);
    let name = sx(slot.wrapping_add(bolt_file::NAME));
    let size = legacy_call(c, FILE_SIZE, &[name])?;
    legacy_call(c, ENSURE_BUDGET, &[cache, bank, size])?;
    loop {
        let data = legacy_call(c, ALLOCATE, &[size, ALLOCATION_NAME, ALLOCATION_FLAGS, 0])?;
        with_bolt_slot(c, slot, |s| s.data = data as u32);
        if data != 0 {
            break;
        }
        legacy_call(c, MUTEX_LOCK, &[ALLOCATION_MUTEX])?;
        legacy_call(c, MUTEX_UNLOCK, &[ALLOCATION_MUTEX])?;
        legacy_call(c, EVICT_BYTES, &[cache, bank, size])?;
    }
    with_bolt_totals(c, totals, |t| {
        t.mem_used = (t.mem_used as u32).wrapping_add(size as u32) as i32
    });
    let (pending, data) = with_bolt_slot(c, slot, |s| {
        let pending = s.is_async != 0;
        s.file_size = size as u32 as i32;
        (pending, s.data)
    });
    if pending {
        with_bolt_slot(c, slot, |s| s.flags = 2);
        let handle = legacy_call(c, ASYNC_LOAD, &[name, sx(data), size])?;
        with_bolt_slot(c, slot, |s| s.async_handle = handle as u32 as i32);
        with_bolt_totals(c, totals, |t| {
            t.num_load_threads = t.num_load_threads.wrapping_add(1)
        });
    } else {
        legacy_call(c, SYNC_LOAD, &[name, sx(data), size])?;
        with_bolt_slot(c, slot, |s| s.flags = 1);
    }
    Ok(())
}

fn load_slot_adapter(c: &mut Cpu) {
    let cache = abi::arg64(c, 0);
    let bank = abi::arg64(c, 1);
    let index = abi::arg(c, 2);
    let ra = c.g[RA][0];
    if bolt_file_load_slot(c, cache, bank, index).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn av_player_set_rate(c: &mut Cpu, player: u64, rate: u64) -> Result<u32, Unwound> {
    let rate = rate.min(0x4000) as u32;
    let audio = c.lw((player as u32).wrapping_add(PLAYER_AUDIO));
    if audio != 0 {
        av_audio_set_pitch(c, audio, u64::from(rate))?;
    }
    // Audio callbacks may replace the timer. The tick callback can then
    // mutate that timer, but replacing the player's pointer is too late.
    let timer = c.lw((player as u32).wrapping_add(PLAYER_TIMER)) as u32;
    let now = legacy_call(c, TIMER_TICKS, &[])? as u32;
    let previous_rate = c.lw(timer.wrapping_add(TIMER_RATE)) as u32;
    let last = c.lw(timer.wrapping_add(TIMER_LAST)) as u32;
    let accumulated = c.ld(timer.wrapping_add(TIMER_ACCUMULATED));
    let elapsed = now.wrapping_sub(last);
    let elapsed = if previous_rate == 0x1000 {
        u64::from(elapsed)
    } else {
        (u64::from(previous_rate) * u64::from(elapsed)) >> 12
    };
    c.sd(
        timer.wrapping_add(TIMER_ACCUMULATED),
        accumulated.wrapping_add(elapsed),
    );
    c.sw(timer.wrapping_add(TIMER_RATE), u64::from(rate));
    c.sw(timer.wrapping_add(TIMER_LAST), u64::from(now));
    Ok(0)
}

fn set_rate_adapter(c: &mut Cpu) {
    let player = abi::arg64(c, 0);
    let rate = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = av_player_set_rate(c, player, rate) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn av_audio_set_pitch(c: &mut Cpu, audio: u64, pitch: u64) -> Result<u64, Unwound> {
    let stream_at = (audio as u32).wrapping_add(AUDIO_STREAM);
    if c.lw(stream_at) == u64::MAX {
        return Ok(0);
    }
    legacy_call(c, SND_LOCK, &[])?;
    let stream = c.lw(stream_at);
    let result = legacy_call(c, SND_SET_PITCH, &[stream, pitch])?;
    legacy_call(c, SND_UNLOCK, &[])?;
    Ok(result)
}

fn audio_pitch_adapter(c: &mut Cpu) {
    let audio = abi::arg64(c, 0);
    let pitch = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = av_audio_set_pitch(c, audio, pitch) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn ps2_sony_codec_internal_release_frame(c: &mut Cpu, codec: u32, frame: u64) {
    let item = frame as u32;
    let references_at = item.wrapping_add(FRAME_REFERENCES);
    let references = (c.lw(references_at) as u32).wrapping_sub(1);
    c.sw(references_at, u64::from(references));
    if references as i32 > 0 {
        return;
    }
    let link = item.wrapping_add(FRAME_LINK);
    let next = c.lw(link.wrapping_add(LINK_NEXT)) as u32;
    let previous = c.lw(link.wrapping_add(LINK_PREVIOUS)) as u32;
    c.sw(previous, u64::from(next));
    let node = if frame == 0 { 0 } else { link };
    c.sw(next.wrapping_add(LINK_PREVIOUS), u64::from(previous));
    c.sw(link.wrapping_add(LINK_NEXT), UNLINKED);
    c.sw(link.wrapping_add(LINK_PREVIOUS), UNLINKED);
    let head = codec.wrapping_add(CODEC_FREE_FRAMES);
    // Unlinking can change this list's tail (including when the frame was
    // already on the free list), so this read belongs after those stores.
    let tail = c.lw(head.wrapping_add(LINK_PREVIOUS)) as u32;
    c.sw(tail, u64::from(node));
    c.sw(head.wrapping_add(LINK_PREVIOUS), u64::from(node));
    c.sw(node.wrapping_add(LINK_NEXT), u64::from(head));
    c.sw(node.wrapping_add(LINK_PREVIOUS), u64::from(tail));
}

fn release_frame_adapter(c: &mut Cpu) {
    let codec = abi::arg(c, 0);
    let frame = abi::arg64(c, 1);
    ps2_sony_codec_internal_release_frame(c, codec, frame);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0019_d8b8, load_slot_adapter, "BoltFile_LoadSlot"),
    (0x003a_e888, set_rate_adapter, "AV_Player_SetRate"),
    (0x003a_ee98, audio_pitch_adapter, "AV_Audio_SetPitch"),
    (
        0x003b_1140,
        release_frame_adapter,
        "PS2_SONY_CODEC_INTERNAL_ReleaseFrame",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee as ee;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f200;
    const MAGIC: u32 = 0x6e13_0011;
    const BASE: u32 = DATA + 0x500000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const VARIANT: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const RESULT: u32 = BASE + 16;
    const FAILURE_PC: u32 = BASE + 24;
    const SIZE_ANSWER: u32 = BASE + 28;
    const ALLOCATIONS: u32 = BASE + 32;
    const FAIL_ALLOCATIONS: u32 = BASE + 36;
    const SLOT: u32 = BASE + 40;
    const CACHE: u32 = BASE + 48;
    const JOURNAL: u32 = BASE + 0x1000;
    const COUNTERS: u32 = BASE + 0x10000;
    const BUFFER: u32 = BASE + 0x14000;
    const REPLACEMENT_BUFFER: u32 = BASE + 0x14800;
    const STRCHR: u32 = 0x0041_6404;
    const STRCPY: u32 = 0x0041_66f4;
    const PLATFORM_OPEN: u32 = 0x003e_3208;
    const PLATFORM_SIZE: u32 = 0x003e_34e8;
    const PLATFORM_CLOSE: u32 = 0x003e_32f8;
    const RETURN_PC: u32 = 0x0010_0010;
    const PLAYER: u32 = BASE + 0x3000;
    const AUDIO: u32 = BASE + 0x3100;
    const OTHER_AUDIO: u32 = BASE + 0x3200;
    const TIMER: u32 = BASE + 0x3300;
    const OTHER_TIMER: u32 = BASE + 0x3400;
    const PITCH_ANSWER: u32 = BASE + 56;
    const TICKS_ANSWER: u32 = BASE + 64;
    const NEXT_STREAM: u32 = BASE + 72;
    const AUDIO_SET_PITCH: u32 = 0x003a_ee98;
    const CODEC: u32 = BASE + 0x3500;
    const FRAME: u32 = BASE + 0x3600;
    const PREVIOUS_NODE: u32 = BASE + 0x3700;
    const NEXT_NODE: u32 = BASE + 0x3800;
    const FREE_TAIL: u32 = BASE + 0x3900;

    fn call_contract(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let count = match record[0] as u32 {
            AUDIO_SET_PITCH => return fakes::Map::Drop(0),
            SND_LOCK | SND_UNLOCK | TIMER_TICKS => 0,
            SND_SET_PITCH => 2,
            FILE_SIZE | PLATFORM_SIZE | PLATFORM_CLOSE | MUTEX_LOCK | MUTEX_UNLOCK => 1,
            STRCHR | STRCPY => 2,
            PLATFORM_OPEN | ASYNC_LOAD | SYNC_LOAD => 3,
            // These untyped helpers' a3 contract is not narrowed. Compare
            // their real inherited residue, without making it a typed input.
            ENSURE_BUDGET | EVICT_BYTES | ALLOCATE => 4,
            _ => return fakes::Map::Keep,
        };
        let mut mapped = *record;
        for value in &mut mapped[1 + count..5] {
            *value = 0;
        }
        if record[0] as u32 == ALLOCATE {
            // allocate::ea_mem_alloc_named never reads the name.
            mapped[2] = 0;
        }
        if record[0] as u32 == SND_SET_PITCH {
            // The installed sndstrm adapter consumes two words.
            mapped[1] = sx(mapped[1] as u32);
            mapped[2] = sx(mapped[2] as u32);
        }
        if !matches!(record[0] as u32, ENSURE_BUDGET | EVICT_BYTES) {
            // The installed owners and external file/string interfaces have
            // no float inputs. Unknown budget/eviction residue stays compared.
            mapped[5] = 0;
            mapped[6] = 0;
        }
        fakes::Map::As(mapped)
    }

    fn record(c: &mut Cpu, target: u32, arguments: usize) -> u32 {
        let index = c.bus.read32(COUNT);
        assert!(index < 32, "bounded control-support journal");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x80;
        c.bus.write32(at, target);
        for argument in 0..arguments {
            if target == ALLOCATE && argument == 1 {
                continue;
            }
            let value = c.g[A0 + argument][0];
            let value = if target == SND_SET_PITCH {
                u64::from(value as u32)
            } else if (difftest::SP - 0x4000..difftest::SP).contains(&(value as u32)) {
                0x5354_4143_4b00 + argument as u64
            } else {
                value
            };
            c.bus.write64(at + 8 + argument as u32 * 8, value);
        }
        at
    }

    fn finish(c: &mut Cpu, target: u32, answer: u64) {
        let index = c.bus.read32(COUNT) - 1;
        fakes::fake_call(c, target);
        let hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3, V1].into_iter().enumerate() {
            c.g[register] = [
                fakes::mix(hash ^ index as u64),
                fakes::mix(hash ^ (index + 16) as u64),
            ];
        }
        for index in 0..4 {
            c.f[12 + index] = fakes::mix(hash ^ (index + 32) as u64) as u32;
        }
        c.f[0] = fakes::mix(hash ^ 64) as u32;
        c.g[V0][0] = answer;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    /// A cache word as the guest sees it (through the live slot or totals when adopted).
    fn peek32(c: &mut Cpu, at: u32) -> u32 {
        c.peek_span(at, 4, |c| c.bus.read32(at))
    }

    fn file_callback(c: &mut Cpu, target: u32) {
        let arguments = match target {
            STRCHR | STRCPY => 2,
            PLATFORM_OPEN | ENSURE_BUDGET | EVICT_BYTES | ASYNC_LOAD | SYNC_LOAD => 3,
            ALLOCATE => 4,
            _ => 1,
        };
        let at = record(c, target, arguments);
        let slot = c.bus.read32(SLOT);
        for (index, offset) in [bolt::STATE, bolt::DATA, bolt::PENDING, bolt::SIZE]
            .into_iter()
            .enumerate()
        {
            let value = peek32(c, slot + offset);
            c.bus.write32(at + 0x30 + index as u32 * 4, value);
        }
        let used = peek32(c, COUNTERS);
        let pending = peek32(c, COUNTERS + 4);
        c.bus.write32(at + 0x40, used);
        c.bus.write32(at + 0x44, pending);
        let variant = c.bus.read32(VARIANT);
        let answer = match target {
            STRCHR => {
                assert_eq!(c.g[A1][0], u64::from(b'|'));
                // This is the installed owner's first actual consumer:
                // omitted a3 has already been killed even on an unwind.
                assert_eq!(c.g[A3][0], 0);
                0
            }
            STRCPY => {
                let to = c.g[A0][0] as u32;
                let from = c.g[A1][0] as u32;
                for index in 0..9 {
                    let byte = c.bus.read8(from + index);
                    c.bus.write8(to + index, byte);
                }
                u64::from(to)
            }
            PLATFORM_OPEN => {
                let out = c.g[A2][0] as u32;
                c.bus.write32(out, 0x1234);
                1
            }
            PLATFORM_SIZE => sx(c.bus.read32(SIZE_ANSWER)),
            PLATFORM_CLOSE => 0,
            ENSURE_BUDGET | EVICT_BYTES => {
                assert_eq!(c.g[A0][0], c.bus.read64(CACHE));
                assert_eq!(c.g[A1][0] as u32, 9);
                assert_eq!(c.g[A2][0], sx(c.bus.read32(SIZE_ANSWER)));
                if variant & 4 != 0 {
                    difftest::store32(c, COUNTERS, 0xffff_fff0);
                    difftest::store32(c, slot + bolt::PENDING, u32::from(variant & 1 == 0));
                }
                0
            }
            ALLOCATE => {
                assert_eq!(c.g[A0][0], sx(c.bus.read32(SIZE_ANSWER)));
                assert_eq!(c.g[A2][0], ALLOCATION_FLAGS);
                assert_eq!(c.g[A3][0], 0);
                let allocation = c.bus.read32(ALLOCATIONS);
                c.bus.write32(ALLOCATIONS, allocation + 1);
                if variant & 4 != 0 {
                    difftest::store32(c, slot + bolt::PENDING, u32::from(variant & 1 == 0));
                    difftest::store32(c, COUNTERS, 0x7fff_fff0);
                }
                if allocation < c.bus.read32(FAIL_ALLOCATIONS) {
                    0
                } else {
                    [
                        u64::from(BUFFER),
                        0x1234_5678_0000_0000 | u64::from(BUFFER),
                        0x0000_0001_0000_0000,
                    ][variant as usize % 3]
                }
            }
            ASYNC_LOAD | SYNC_LOAD => {
                assert_eq!(c.g[A0][0], sx(slot + bolt::NAME));
                let data = sx(peek32(c, slot + bolt::DATA));
                assert_eq!(c.g[A1][0], data);
                assert_eq!(c.g[A2][0], sx(c.bus.read32(SIZE_ANSWER)));
                assert_eq!(peek32(c, slot + bolt::SIZE), c.bus.read32(SIZE_ANSWER),);
                if target == ASYNC_LOAD {
                    assert_eq!(peek32(c, slot + bolt::STATE), 2);
                }
                // The completion may update the count/state and buffer.
                // Only the synchronous state store follows the call.
                difftest::store32(
                    c,
                    COUNTERS + 4,
                    [0xffff_ffff, 0x7fff_ffff, 0x8000_0000, 0][variant as usize % 4],
                );
                difftest::store32(c, slot + bolt::STATE, 0x8765_4321);
                difftest::store32(c, slot + bolt::DATA, REPLACEMENT_BUFFER);
                difftest::store32(c, slot + bolt::PENDING, 0x8000_0000);
                0x8765_4321_f123_4567
            }
            MUTEX_LOCK | MUTEX_UNLOCK => {
                assert_eq!(c.g[A0][0], ALLOCATION_MUTEX);
                0
            }
            _ => unreachable!(),
        };
        finish(c, target, answer);
    }

    macro_rules! fake_callee {
        ($fake:ident, $previous:ident, $target:expr, $generated:path) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                file_callback(c, $target);
            }
        };
    }

    fake_callee!(
        fake_strchr,
        PREV_STRCHR,
        STRCHR,
        ee::s15::f_00416404__generated
    );
    fake_callee!(
        fake_strcpy,
        PREV_STRCPY,
        STRCPY,
        ee::s15::f_004166f4__generated
    );
    fake_callee!(
        fake_open,
        PREV_OPEN,
        PLATFORM_OPEN,
        ee::s14::f_003e3208__generated
    );
    fake_callee!(
        fake_size,
        PREV_SIZE,
        PLATFORM_SIZE,
        ee::s14::f_003e34e8__generated
    );
    fake_callee!(
        fake_close,
        PREV_CLOSE,
        PLATFORM_CLOSE,
        ee::s14::f_003e32f8__generated
    );
    fake_callee!(
        fake_ensure,
        PREV_ENSURE,
        ENSURE_BUDGET,
        ee::s03::f_0019d578__generated
    );
    fake_callee!(
        fake_evict,
        PREV_EVICT,
        EVICT_BYTES,
        ee::s03::f_0019d738__generated
    );
    fake_callee!(
        fake_allocate,
        PREV_ALLOCATE,
        ALLOCATE,
        ee::s10::f_00317e30__generated
    );
    fake_callee!(
        fake_mutex_lock,
        PREV_MUTEX_LOCK,
        MUTEX_LOCK,
        ee::s14::f_003e5700__generated
    );
    fake_callee!(
        fake_mutex_unlock,
        PREV_MUTEX_UNLOCK,
        MUTEX_UNLOCK,
        ee::s14::f_003e5760__generated
    );
    fake_callee!(
        fake_async_load,
        PREV_ASYNC_LOAD,
        ASYNC_LOAD,
        ee::s14::f_003df748__generated
    );
    fake_callee!(
        fake_sync_load,
        PREV_SYNC_LOAD,
        SYNC_LOAD,
        ee::s14::f_003e1bb8__generated
    );

    static PREV_FILE_SIZE: AtomicUsize = AtomicUsize::new(0);

    fn composed_file_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_FILE_SIZE, ee::s10::f_00317f60__generated);
        }
        let path = abi::arg(c, 0);
        let ra = c.g[RA][0];
        if let Ok(size) = ssx3_game_sys::eafile::ea_file_get_path_size_checked(c, path) {
            c.g[V0][0] = sx(size);
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = u64::from(RETURN_PC);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(VARIANT, seed % 8);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(FAILURE_PC, 0);
        for offset in (0..32 * 0x80).step_by(4) {
            c.bus.write32(JOURNAL + offset, 0);
        }
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register] = [
                0x8123_4567_8000_0000 ^ (u64::from(seed) << 8) ^ index as u64,
                0xfedc_ba98_7654_3210 ^ u64::from(seed) ^ index as u64,
            ];
        }
    }

    fn setup_file(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0019_d8b8);
        let base = COUNTERS - bolt::USED;
        let index = 240 + seed % 16;
        let slot = base + 9 * bolt::BANK_BYTES + index * bolt::SLOT_BYTES;
        assert!((BASE..BASE + 0x20000).contains(&slot));
        let cache = 0x8123_4567_0000_0000 | u64::from(base);
        c.g[A0][0] = cache;
        c.g[A1][0] = 0x1234_5678_0000_0009;
        c.g[A2][0] = 0x8000_0000_0000_0000 | u64::from(index);
        c.bus.write64(CACHE, cache);
        c.bus.write32(SLOT, slot);
        c.bus
            .write32(SIZE_ANSWER, [0, 1, 0x20, 0x8000_0020][seed as usize % 4]);
        c.bus.write32(ALLOCATIONS, 0);
        c.bus.write32(FAIL_ALLOCATIONS, seed % 3);
        c.bus
            .write32(UNWIND_AT, if seed / 8 < 16 { seed / 8 } else { u32::MAX });
        c.bus.write32(COUNTERS, 0xffff_fff0);
        c.bus.write32(COUNTERS + 4, 0x7fff_ffff);
        for offset in (0..bolt::SLOT_BYTES).step_by(4) {
            c.bus.write32(slot + offset, 0x1111_1111);
        }
        for (index, byte) in b"slot.bin\0".iter().copied().enumerate() {
            c.bus.write8(slot + bolt::NAME + index as u32, byte);
        }
        c.bus.write32(slot + bolt::PENDING, seed & 1);
        // Half of the seeds run with the slot and the totals adopted (the rest of the manager's
        // extent holds other fixture data here), their guest words inverted so a raw read shows;
        // the fakes go through `peek32` and `difftest::store32`.
        if fakes::mix(0x19d8_b800_0000_0000 ^ u64::from(seed)) & 1 == 0 {
            difftest::adopt_stale::<bolt_file::BoltSlot>(c, slot);
            difftest::adopt_stale::<bolt_file::BoltTotals>(c, COUNTERS);
        }
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317F60),
            composed_file_size,
            &PREV_FILE_SIZE,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416404),
            fake_strchr,
            &PREV_STRCHR,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            fake_strcpy,
            &PREV_STRCPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E3208),
            fake_open,
            &PREV_OPEN,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E34E8),
            fake_size,
            &PREV_SIZE,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E32F8),
            fake_close,
            &PREV_CLOSE,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019D578),
            fake_ensure,
            &PREV_ENSURE,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019D738),
            fake_evict,
            &PREV_EVICT,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            fake_allocate,
            &PREV_ALLOCATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E5700),
            fake_mutex_lock,
            &PREV_MUTEX_LOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E5760),
            fake_mutex_unlock,
            &PREV_MUTEX_UNLOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF748),
            fake_async_load,
            &PREV_ASYNC_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E1BB8),
            fake_sync_load,
            &PREV_SYNC_LOAD,
        );
    }

    fn run(c: &mut Cpu, body: GuestFn, returns_value: bool) {
        body(c);
        if c.pc == RETURN_PC {
            c.bus.write32(OUTCOME, 1);
            if returns_value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            assert_eq!(c.pc & 0xffff_0000, 0xdead_0000);
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(FAILURE_PC, c.pc);
        }
    }

    fn old_load_slot(c: &mut Cpu) {
        run(c, ee::s03::f_0019d8b8__generated, false);
    }

    fn new_load_slot(c: &mut Cpu) {
        run(c, load_slot_adapter, false);
    }

    #[test]
    fn bolt_file_load_slot_boundary() {
        // Compose the installed FileSize owner, including its unconditional
        // incoming-a3 kill. Zero/one/two allocation failures, zero/high-word
        // allocation results, sync/async, wrapping sizes/counters, callback
        // mutations and an unwind at every external call are covered.
        fakes::boundary_mapped(
            old_load_slot,
            new_load_slot,
            144,
            &setup_file,
            call_contract,
            &[],
        );
    }

    fn timer_fixture(c: &mut Cpu, timer: u32, variant: u32) {
        c.bus.write32(
            timer + TIMER_RATE,
            [
                0x1000,
                0,
                1,
                0x4000,
                0xffff_ffff,
                0x8000_0000,
                0xfff,
                0x1001,
            ][variant as usize % 8],
        );
        c.bus.write32(
            timer + TIMER_LAST,
            [0, 0xffff_fff0, 0x8000_0000, 1][variant as usize % 4],
        );
        c.bus.write64(
            timer + TIMER_ACCUMULATED,
            [
                0,
                u64::MAX - 3,
                0x8000_0000_ffff_fff0,
                0x1234_5678_89ab_cdef,
            ][variant as usize % 4],
        );
    }

    fn movie_callback(c: &mut Cpu, target: u32) {
        let at = record(c, target, usize::from(target == SND_SET_PITCH) * 2);
        let timer = c.bus.read32(PLAYER + PLAYER_TIMER);
        let stream = c.bus.read32(AUDIO + AUDIO_STREAM);
        c.bus.write32(at + 0x30, timer);
        c.bus.write32(at + 0x34, stream);
        let variant = c.bus.read32(VARIANT);
        let answer = match target {
            SND_LOCK => {
                if variant & 1 != 0 {
                    let stream = c.bus.read32(NEXT_STREAM);
                    c.bus.write32(AUDIO + AUDIO_STREAM, stream);
                    c.bus.write32(PLAYER + PLAYER_AUDIO, OTHER_AUDIO);
                    c.bus.write32(PLAYER + PLAYER_TIMER, OTHER_TIMER);
                }
                0x8123_4567_ffff_ffff
            }
            SND_SET_PITCH => {
                assert_eq!(c.g[A0][0], sx(c.bus.read32(AUDIO + AUDIO_STREAM)));
                if variant & 2 != 0 {
                    c.bus.write32(AUDIO + AUDIO_STREAM, 0xffff_ffff);
                    c.bus.write32(PLAYER + PLAYER_TIMER, OTHER_TIMER);
                }
                c.bus.read64(PITCH_ANSWER)
            }
            SND_UNLOCK => {
                if variant & 4 != 0 {
                    c.bus.write32(PLAYER + PLAYER_TIMER, TIMER);
                }
                0x1234_5678_0000_0000
            }
            TIMER_TICKS => {
                // SetRate already selected this timer, but has not read its
                // bookkeeping yet. Exercise both sides of that call barrier.
                timer_fixture(c, timer, variant);
                c.bus.write32(
                    PLAYER + PLAYER_TIMER,
                    if timer == TIMER { OTHER_TIMER } else { TIMER },
                );
                c.bus.read64(TICKS_ANSWER)
            }
            _ => unreachable!(),
        };
        finish(c, target, answer);
    }

    macro_rules! fake_movie_callee {
        ($fake:ident, $previous:ident, $target:expr, $generated:path) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                movie_callback(c, $target);
            }
        };
    }

    fake_movie_callee!(
        fake_sound_lock,
        PREV_SOUND_LOCK,
        SND_LOCK,
        ee::s13::f_003b58a0__generated
    );
    fake_movie_callee!(
        fake_sound_unlock,
        PREV_SOUND_UNLOCK,
        SND_UNLOCK,
        ee::s13::f_003b58d8__generated
    );
    fake_movie_callee!(
        fake_pitch,
        PREV_PITCH,
        SND_SET_PITCH,
        ee::s13::f_003b7fb8__generated
    );
    fake_movie_callee!(
        fake_ticks,
        PREV_TICKS,
        TIMER_TICKS,
        ee::s14::f_003e4e98__generated
    );

    static PREV_AUDIO_PITCH: AtomicUsize = AtomicUsize::new(0);

    fn composed_audio_pitch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_AUDIO_PITCH, ee::s13::f_003aee98__generated);
        }
        ee::s13::f_003aee98__generated(c);
    }

    fn setup_movie(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.bus.write32(PLAYER + PLAYER_AUDIO, AUDIO);
        c.bus.write32(PLAYER + PLAYER_TIMER, TIMER);
        c.bus.write32(AUDIO + AUDIO_STREAM, 0x8000_0001);
        c.bus.write32(OTHER_AUDIO + AUDIO_STREAM, 0x1234_5678);
        c.bus.write32(
            NEXT_STREAM,
            [0, 7, 0x8000_0000, 0xffff_ffff][seed as usize % 4],
        );
        c.bus.write64(
            PITCH_ANSWER,
            [
                0,
                1,
                0xffff_ffff_ffff_fff8,
                0x0000_0001_0000_0000,
                0x8123_4567_89ab_cdef,
                u64::MAX,
                0x0000_0001_ffff_ffff,
                0xffff_ffff_0000_0000,
            ][seed as usize % 8],
        );
        c.bus.write64(
            TICKS_ANSWER,
            [0, 0x0000_0001_0000_0008, 0x8000_0000, 0x1234_5678_ffff_fff0][seed as usize % 4],
        );
        timer_fixture(c, TIMER, seed.wrapping_add(1));
        timer_fixture(c, OTHER_TIMER, seed.wrapping_add(2));
        if seed >= 64 {
            c.bus.write32(UNWIND_AT, (seed - 64) / 8);
        }
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B58A0),
            fake_sound_lock,
            &PREV_SOUND_LOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B58D8),
            fake_sound_unlock,
            &PREV_SOUND_UNLOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B7FB8),
            fake_pitch,
            &PREV_PITCH,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E4E98),
            fake_ticks,
            &PREV_TICKS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AEE98),
            composed_audio_pitch,
            &PREV_AUDIO_PITCH,
        );
    }

    fn old_set_rate(c: &mut Cpu) {
        run(c, ee::s13::f_003ae888__generated, true);
    }

    fn new_set_rate(c: &mut Cpu) {
        run(c, set_rate_adapter, true);
    }

    #[test]
    fn av_player_set_rate_boundary() {
        // Compose the real old Audio_SetPitch, dropping only that internal
        // call. All clamp edges (including noncanonical high words), absent
        // audio, absent/live streams, every timer scaling arm, u32/u64 wrap,
        // callback pointer/field mutations and all four unwinds are covered.
        fakes::boundary_mapped(
            old_set_rate,
            new_set_rate,
            96,
            &|c, seed| {
                setup_movie(c, seed, 0x003a_e888);
                c.g[A0][0] = 0x8123_4567_0000_0000 | u64::from(PLAYER);
                c.g[A1][0] = [
                    0,
                    1,
                    0x1000,
                    0x4000,
                    0x4001,
                    u64::MAX,
                    0x0000_0001_0000_0000,
                    0x1234_5678_0000_1000,
                ][seed as usize / 8 % 8];
                match seed % 8 {
                    0 | 1 => c.bus.write32(PLAYER + PLAYER_AUDIO, 0),
                    2 | 3 => c.bus.write32(AUDIO + AUDIO_STREAM, u32::MAX),
                    _ => {}
                }
            },
            call_contract,
            &[],
        );
    }

    fn old_audio_pitch(c: &mut Cpu) {
        run(c, ee::s13::f_003aee98__generated, true);
    }

    fn new_audio_pitch(c: &mut Cpu) {
        run(c, audio_pitch_adapter, true);
    }

    #[test]
    fn av_audio_set_pitch_boundary() {
        // Missing and live streams, including a stream replaced by -1 under
        // the lock; full-width pitch forwarding and answers, unlock clobbers,
        // callback mutations and an unwind from each of the three calls.
        fakes::boundary_mapped(
            old_audio_pitch,
            new_audio_pitch,
            96,
            &|c, seed| {
                setup_movie(c, seed, 0x003a_ee98);
                c.g[A0][0] = 0x1234_5678_0000_0000 | u64::from(AUDIO);
                c.g[A1][0] = [
                    0,
                    0x1000,
                    0x4000,
                    0x4001,
                    0xffff_ffff,
                    0xffff_ffff_ffff_ffff,
                    0x8000_0000_0000_0001,
                    0x1234_5678_0000_1000,
                ][seed as usize / 8 % 8];
                if seed % 4 == 0 {
                    c.bus.write32(AUDIO + AUDIO_STREAM, u32::MAX);
                }
            },
            call_contract,
            &[],
        );
    }

    fn old_release_frame(c: &mut Cpu) {
        run(c, ee::s13::f_003b1140__generated, false);
    }

    fn new_release_frame(c: &mut Cpu) {
        run(c, release_frame_adapter, false);
    }

    #[test]
    fn ps2_sony_codec_internal_release_frame_boundary() {
        // Retained/last/zero/negative/wrapping references; empty/nonempty free
        // lists, self rings, already-free and inconsistent ownership, plus
        // null and high-word-only frame values. No additional validation or
        // null shortcut is invented: even invalid inputs retain the old writes.
        fakes::boundary_mapped(
            old_release_frame,
            new_release_frame,
            80,
            &|c, seed| {
                setup(c, seed, 0x003b_1140);
                let head = CODEC + CODEC_FREE_FRAMES;
                let link = FRAME + FRAME_LINK;
                c.g[A0][0] = 0x8123_4567_0000_0000 | u64::from(CODEC);
                c.g[A1][0] = if seed / 8 % 2 == 0 {
                    u64::from(FRAME)
                } else {
                    0x1234_5678_0000_0000 | u64::from(FRAME)
                };
                c.bus.write32(FRAME, 0x7654_3210);
                c.bus.write32(FRAME + 4, 0x8765_4321);
                c.bus.write32(
                    FRAME + FRAME_REFERENCES,
                    [1, 2, 0, u32::MAX, 0x8000_0000, 0x8000_0001, 0x7fff_ffff, 3]
                        [seed as usize % 8],
                );
                c.bus.write32(link, NEXT_NODE);
                c.bus.write32(link + LINK_PREVIOUS, PREVIOUS_NODE);
                c.bus.write32(NEXT_NODE + LINK_PREVIOUS, link);
                c.bus.write32(PREVIOUS_NODE, link);
                c.bus.write32(head, FREE_TAIL);
                c.bus.write32(head + LINK_PREVIOUS, FREE_TAIL);
                c.bus.write32(FREE_TAIL, head);
                c.bus.write32(FREE_TAIL + LINK_PREVIOUS, head);
                match seed / 8 % 5 {
                    0 => {
                        c.bus.write32(head, head);
                        c.bus.write32(head + LINK_PREVIOUS, head);
                    }
                    1 => {
                        c.bus.write32(link, link);
                        c.bus.write32(link + LINK_PREVIOUS, link);
                    }
                    2 => {
                        c.bus.write32(head, link);
                        c.bus.write32(head + LINK_PREVIOUS, link);
                        c.bus.write32(link, head);
                        c.bus.write32(link + LINK_PREVIOUS, head);
                    }
                    3 => {
                        c.bus.write32(PREVIOUS_NODE, NEXT_NODE);
                        c.bus.write32(NEXT_NODE + LINK_PREVIOUS, PREVIOUS_NODE);
                    }
                    _ => {
                        c.bus.write32(link, head);
                        c.bus.write32(head + LINK_PREVIOUS, FREE_TAIL);
                    }
                }
                if seed >= 64 {
                    // The fresh machine's zero page is the actual invalid
                    // target, not private fixture storage outside our range.
                    assert_eq!(c.bus.read32(FRAME_REFERENCES), 0);
                    c.g[A1][0] = if seed & 1 == 0 {
                        0
                    } else {
                        0x1234_5678_0000_0000
                    };
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}

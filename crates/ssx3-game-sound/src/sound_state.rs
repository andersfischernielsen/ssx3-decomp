//! Typed state for the small sound managers (`docs/plans/typed-state.md`): the guest layout of
//! each struct survives only as its view, written back at the RAM dump, at a free and after
//! each side of a boundary test.

use ssx3_game_base::audio::MemberFn;

ssx3_ee_rt::guest_struct! {
    /// One listener's nearby-emitter list of `cWorldSound` (0x120 bytes at the sound object and
    /// again at `+0x120`): how many emitters are near, their ids, and the position the list was
    /// built for. The word at `+0x11c` is both the position's `w` and the refresh flag the
    /// rebuild checks (0.0f means always rebuild). Lists are adopted one by one, keyed by their
    /// own address: `cWorldSound_RefreshNearbyEmitters` is handed a list, not the sound object.
    pub struct WorldSoundList: 0x120 {
        0x000 => pub count: u32,
        0x004 => pub ids: [u32; 67],
        0x110 => pub pos: [u32; 4],
    }
}

/// Entry `i` of the world-sound list at `list`. Past the 67 ids it is the word that follows them
/// in the guest layout: the list's own position, then the next list.
pub fn world_sound_list_entry(c: &mut ssx3_ee_rt::Cpu, list: u32, i: u32) -> u32 {
    if i < 67 {
        c.read_object::<WorldSoundList, _>(list, |l| l.ids[i as usize])
    } else {
        let at = list.wrapping_add(4).wrapping_add(i.wrapping_mul(4));
        c.peek_at(&[at], |c| c.bus.read32(at))
    }
}

ssx3_ee_rt::guest_struct! {
    /// One playing sound of the bank monitor (`BankMonitorInstance`, 0xc0 bytes; 64 of them in
    /// one allocation behind the monitor, adopted one by one at `base + i * 0xc0`). What plays
    /// it (`kind`: 0 free, 1 voice, 2 MIDI, 3 stream), its driver handle, what it plays (the
    /// bank and sample, or a stream and its name), where it is, its per-frame callback, and the
    /// pan, pitch and volume last sent. Floats keep their bits. The rest of a stream's name
    /// (`+0x14..+0x50`) stays guest bytes: `strcpy` writes it (in a lent span) and nothing reads
    /// it back.
    pub struct BankMonitorInstance: 0xc0 {
        0x00 => pub kind: u32,
        0x04 => pub handle: u32,
        0x08 => pub playing: u32,
        0x0c => pub bank: u32,
        0x10 =>
            /// The sample: a voice's patch, a MIDI player's sequence
            /// (`SoundRequest_SetBankSample`). A stream's name starts here instead.
            pub sample: u32,
        0x50 => pub stream_offset: u32,
        0x54 => pub fading: u32,
        0x58 => pub locked: u32,
        0x5c => pub distance: u32,
        0x60 => pub gain_ptr: u32,
        0x64 => pub volume: u32,
        0x68 => pub position: u32,
        0x70 =>
            /// The copy of a static source's position (`mPosStatic`); `position` then points
            /// here.
            pub source: [u32; 4],
        0x80 => pub owner: u32,
        0x84 => pub player: u32,
        0x88 => pub radius: u32,
        0x8c => pub range: u32,
        0x90 => pub gain: u32,
        0x94 => pub fixed_volume: u32,
        0x98 => pub volume_scale: u32,
        0x9c => pub close_on_end: u32,
        0xa0 => pub word_a0: u32,
        0xa4 => pub word_a4: u32,
        0xa8 =>
            /// The per-frame callback, `(audio system->*callback)(instance, dt)`
            /// (`SSXAudioSystem_UpdateBankMonitorInstance`), taken from the play options.
            pub callback: MemberFn,
        0xb0 => pub sent_pitch: u32,
        0xb4 => pub sent_volume: u32,
        0xb8 => pub sent_pan: u32,
    }
    skip [(0x14, 0x3c)]
}

/// The offset of [`BankMonitorInstance::source`].
pub const INSTANCE_SOURCE: u32 = 0x70;

/// The pointer to a member function stored as the two words `lo` (delta, index) and `hi` (the
/// function), as the play options' table holds it outside the typed audio system.
pub fn member_fn_from_words(lo: u32, hi: u32) -> MemberFn {
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&lo.to_le_bytes());
    bytes[4..].copy_from_slice(&hi.to_le_bytes());
    <MemberFn as ssx3_ee_rt::guest_struct::GuestField>::from_le(&bytes)
}

/// The source position (x, y, z bit patterns) of the instance `inst` whose `position` pointer
/// is `pos`: its own copy, typed, when the pointer points there; otherwise the caller's
/// position, often a rider's own, read through a window.
pub fn instance_source(c: &mut ssx3_ee_rt::Cpu, inst: u32, pos: u32) -> [u32; 3] {
    if pos == inst.wrapping_add(INSTANCE_SOURCE) {
        let s = c.read_object::<BankMonitorInstance, _>(inst, |i| i.source);
        return [s[0], s[1], s[2]];
    }
    c.peek_at(&[pos], |c| {
        [
            crate::guest::Addr(pos).read_u32(c),
            crate::guest::Addr(pos.wrapping_add(4)).read_u32(c),
            crate::guest::Addr(pos.wrapping_add(8)).read_u32(c),
        ]
    })
}

ssx3_ee_rt::guest_struct! {
    /// One voice of the crowd (`cCrowdInstance`, 0x190 bytes; the `CrowdInstances` allocation
    /// holds one after another behind its 0x10-byte header, adopted one by one at
    /// `base + i * 0x190`). Its fifteen sound sources, the three per-source records (sample,
    /// handle, how many objects use it, position, index), and the cheer it is playing. Floats
    /// keep their bits. The words at `+0x04..+0x10` keep their bytes.
    pub struct CrowdInstance: 0x190 {
        0x00 => pub id_word: u32,
        0x10 => pub pos: [u32; 4],
        0x20 => pub sources: [[u32; 3]; 15],
        0xd4 => pub source_count: u32,
        0xd8 => pub handle: u32,
        0xe0 => pub g0_head: [u32; 4],
        0x100 => pub g0_tail: [u32; 4],
        0x110 => pub g1_head: [u32; 4],
        0x130 => pub g1_tail: [u32; 4],
        0x140 => pub g2_head: [u32; 4],
        0x160 => pub g2_tail: [u32; 4],
        0x170 => pub mode: u32,
        0x174 => pub cheer_handle: u32,
        0x178 => pub loudness: u32,
        0x17c => pub vol_control: u32,
        0x180 => pub state: u32,
        0x184 => pub cheer_kind: u32,
        0x188 => pub volume: u32,
        0x18c => pub reaction: u32,
    }
    skip [(0xf0, 0x10), (0x120, 0x10), (0x150, 0x10)]
}

ssx3_ee_rt::guest_struct! {
    /// One world sound trigger (`WorldTriggerInstance`, 0x70 bytes; 40 in the array behind
    /// the trigger manager, adopted one by one at `array + i * 0x70`). What it matches, where
    /// it is, the bank and sample it plays, the handle it is playing on, and the swap-trigger
    /// name (a byte string, compared in Rust). Floats keep their bits.
    pub struct WorldTriggerInstance: 0x70 {
        0x00 => pub in_use: u32,
        0x04 => pub object_ref: u32,
        0x08 => pub vol_num: u32,
        0x0c => pub audio_trigger: u32,
        0x10 => pub volume: u32,
        0x14 => pub positional: u32,
        0x30 => pub audio_handle: u32,
        0x34 => pub touch: u32,
        0x38 => pub crowd: u32,
        0x3c => pub viewport: u32,
        0x60 => pub bank_ref: u32,
        0x64 => pub patch_ref: u32,
        0x68 => pub last_frame: u32,
        0x6c => pub decrease: u32,
    }
    skip [(0x20, 0x10), (0x40, 0x20)]
}

ssx3_ee_rt::guest_struct! {
    /// The world trigger manager (`cWorldTriggerManager`, 0x344 bytes): its trigger
    /// instances, the objects hit since the last reset, and the loaded trigger definitions.
    /// The trigger table and the info file it points into stay guest buffers.
    pub struct WorldTriggerManager: 0x344 {
        0x000 => pub instances: u32,
        0x004 => pub hit_objects: [u32; 200],
        0x324 => pub num_hit_objects: u32,
        0x328 => pub last_hit_object: u32,
        0x32c => pub last_hit_checked: u32,
        0x330 => pub last_hit_result: u32,
        0x334 => pub monitor_triggers: u32,
        0x338 => pub trigger_info_file: u32,
        0x33c => pub trigger_table: u32,
        0x340 => pub num_triggers: u32,
    }
}

/// Read the crowd instance at `addr`. Voice -1 (nobody plays on this machine) names the bytes
/// before the first instance: those are read where they are.
pub(crate) fn read_crowd<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&CrowdInstance) -> R,
) -> R {
    if c.live_object::<CrowdInstance>(addr).is_some() {
        return c.read_object(addr, f);
    }
    c.peek_span(addr, CrowdInstance::SIZE, |c| c.read_object(addr, f))
}

/// Change the crowd instance at `addr`; for voice -1 the bytes before the first instance, which
/// stay with whoever owns them (the last word but one of them counts the instances).
pub(crate) fn change_crowd<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&mut CrowdInstance) -> R,
) -> R {
    if c.live_object::<CrowdInstance>(addr).is_some() {
        return c.with_view(addr, f);
    }
    c.lend_span(addr, CrowdInstance::SIZE, |c| c.with_view(addr, f))
}

/// One word of a crowd instance's record `g` (words 0..4 and 8..12; the position words
/// 4..8 between them are lent by address and stay on the bus).
pub fn crowd_group_word(i: &CrowdInstance, g: usize, w: usize) -> u32 {
    let (head, tail) = match g {
        0 => (&i.g0_head, &i.g0_tail),
        1 => (&i.g1_head, &i.g1_tail),
        _ => (&i.g2_head, &i.g2_tail),
    };
    if w < 4 { head[w] } else { tail[w - 8] }
}

/// Set one word of a crowd instance's record `g` (same ranges as [`crowd_group_word`]).
pub fn crowd_group_set(i: &mut CrowdInstance, g: usize, w: usize, v: u32) {
    let (head, tail) = match g {
        0 => (&mut i.g0_head, &mut i.g0_tail),
        1 => (&mut i.g1_head, &mut i.g1_tail),
        _ => (&mut i.g2_head, &mut i.g2_tail),
    };
    if w < 4 {
        head[w] = v;
    } else {
        tail[w - 8] = v;
    }
}

/// Halts unless the name at `src` ends within the `room` bytes its object has for it: `strcpy`
/// would run on into the next object. The game's longest stream name has 68 characters, its
/// longest swap trigger name 17.
pub(crate) fn check_name(
    c: &mut ssx3_ee_rt::Cpu,
    src: u32,
    room: u32,
) -> Result<(), crate::call::Unwound> {
    if (0..room).any(|i| c.bus.read8(src.wrapping_add(i)) == 0) {
        return Ok(());
    }
    let what = format!("the sound name at {src:#x} overruns its {room} bytes");
    Err(crate::guest_call::halt(c, &what))
}

/// `strcmp` of the instance's swap name against the guest string at `other`, as the old call
/// answered it (the difference of the first two bytes that differ, NUL included).
pub fn world_trigger_name_cmp(c: &mut ssx3_ee_rt::Cpu, inst: u32, other: u32) -> i32 {
    let mut name = [0u8; 32];
    for (k, b) in name.iter_mut().enumerate() {
        *b = c.bus.read8(inst.wrapping_add(0x40 + k as u32));
    }
    let mut k = 0usize;
    loop {
        let a = name.get(k).copied().unwrap_or(0);
        let b = c.bus.read8(other.wrapping_add(k as u32));
        if a != b {
            return a as i32 - b as i32;
        }
        if a == 0 {
            return 0;
        }
        k += 1;
    }
}

/// For fixtures: adopts the `T` at `addr` as its block holds it, then turns every byte it owns
/// there around, so that a raw read of the block, or a raw write to it, gives another result.
/// The generated side writes the object back ([`ssx3_ee_rt::Cpu::release_object`]) before it runs.
#[cfg(test)]
pub(crate) fn adopt_stale<T: ssx3_ee_rt::GuestObject>(c: &mut ssx3_ee_rt::Cpu, addr: u32) {
    c.object::<T>(addr);
    for (at, len) in T::guard_ranges() {
        for a in addr + at..addr + at + len {
            let byte = c.bus.read8(a);
            c.bus.write8(a, !byte);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::WorldSoundList::check_layout();
        assert_eq!(super::WorldSoundList::SIZE, 0x120);
        super::BankMonitorInstance::check_layout();
        assert_eq!(super::BankMonitorInstance::SIZE, 0xc0);
    }

    #[test]
    fn a_member_from_words_takes_delta_index_and_function() {
        let m = super::member_fn_from_words(0xffff_0004, 0x0029_e4a0);
        assert_eq!((m.delta, m.index, m.pfn), (4, -1, 0x0029_e4a0));
    }

    #[test]
    fn view_round_trips() {
        use ssx3_ee_rt::{Cpu, GuestObject};
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x120u32).map(|i| (i * 7 + 3) as u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut list = super::WorldSoundList::load(&mut c.bus, base);
        list.count = 2;
        list.ids[0] = 0xdead_beef;
        list.pos = [1, 2, 3, 0x3f80_0000];
        list.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 2);
        assert_eq!(c.bus.read32(base + 4), 0xdead_beef);
        assert_eq!(c.bus.read32(base + 0x11c), 0x3f80_0000);
        // A word no field names (id 66) survives the round trip.
        assert_eq!(
            c.bus.read32(base + 4 + 66 * 4),
            u32::from_le_bytes([bytes[268], bytes[269], bytes[270], bytes[271]])
        );
    }
}

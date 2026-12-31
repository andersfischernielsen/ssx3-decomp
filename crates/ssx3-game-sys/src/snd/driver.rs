//! The SND library's driver API over typed state (`docs/porting/sound-native.md`, the channel
//! layer): the tick, event and service callback tables, the change callbacks, the configuration
//! (`SND_GetConfig`, `SND_SetConfig`, `SND_SetDefaultConfig`, `SND_ApplyConfig`), `SND_Init`, the
//! timer service, the master volume and the VBlank counter, and the sound heap's header setup.
//!
//! The driver scalars (`sndgs` +0x174 .. +0x338 and the small globals around it) are fields of
//! `Driver` in `snd(c).driver`, the channel table is `snd(c).channels`
//! ([`super::state::SndState`]). What stays guest memory: the settings (`crate::snd_state`, the
//! start of `sndgs`), the heap header pointer (`sndgs + 0x234`) and the heap itself, the
//! change-callback nodes, the IOP voice block, and every guest callback (called by address with
//! `gcall`, after the borrow of the state ends).
//!
//! Calls into code that is still register-level, or into SND entry points other code may
//! re-hook, stay `gcall`s by address (`SND_Lock` / `SND_Unlock`, `SND_ApplyConfig`,
//! `SND_SetDefaultConfig`, the IOP init and shutdown, the pan tables, the service-callback run),
//! so the call logs match the old bodies'.
//!
//! Not reproduced on purpose: `SND_Init` no longer takes the channel table and the bank table
//! from the SND heap (`SND_MemAlloc`): they are `Vec`s of the state, so the heap's later blocks
//! sit lower than before. The table pointers (`sndgs` +0x1f0, +0x1f4) are not written. A
//! callback table slot past its table (a seventh tick callback, a fifth event callback) panics:
//! the old code wrote the next field of `sndgs`.

use super::state::{BankSlot, Channel, snd};
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::{
    self, SndOptions, max_banks, output_channels, read_set, read_settings, with_set, with_settings,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// The driver state block (`SNDGLOBALSTATE`, `sndgs`): only its settings part (the options
/// record, lent to `SND_GetConfig` / `SND_SetConfig` by `SND_Init`) and the heap header pointer
/// are still guest memory.
const STATE: u32 = 0x0050_a8e8;
/// The sound heap header's pointer (`sndgs + 0x234`, `mm`): guest memory until the heap is its
/// own step.
const HEAP_PTR: u32 = STATE + 0x234;

/// Callees and guest data of the functions below.
mod k {
    // Callees still register-level (or typed and called by address).
    pub const RUN_SERVICE_CALLBACKS: u32 = 0x003c_60e0;
    pub const SET_DEFAULT_CONFIG: u32 = 0x003c_0c90;
    pub const APPLY_CONFIG: u32 = 0x003c_0e28;
    pub const MUTEX_INIT: u32 = 0x003c_3300;
    pub const MUTEX_DELETE: u32 = 0x003c_3358;
    pub const LOCK: u32 = 0x003b_58a0;
    pub const UNLOCK: u32 = 0x003b_58d8;
    pub const IOP_INIT: u32 = 0x003c_1b80;
    pub const IOP_SHUTDOWN: u32 = 0x003c_2268;
    pub const INIT_PAN_TABLES: u32 = 0x003b_c0b0;
    pub const REAL_ADDEXIT: u32 = 0x003e_4a30;
    pub const TIMER_SERVICE: u32 = 0x003b_5450;
    pub const ABORT_MSG: u32 = 0x003b_5470;
    pub const EXIT_HANDLER: u32 = 0x003b_c910;

    // Guest data.
    /// A byte `SND_Init` always writes (0x53).
    pub const INIT_BYTE: u32 = 0x0044_e180;
    /// `char*`: the default IOP module path (`D_0044DD3C`).
    pub const MODULE_PATH: u32 = 0x0044_dd3c;
    /// The IOP voice block pointer (`D_0050B9B0`); its byte `+0x13` is the IOP resample quality.
    pub const VOICE_BLOCK: u32 = 0x0050_b9b0;
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// The index of a callback table's slot `i` (the old code's signed byte count): panics past the
/// table, where the old code reached the next field of `sndgs`.
fn slot(i: i32, len: usize, what: &str) -> usize {
    assert!(
        i >= 0 && (i as usize) < len,
        "SND: {what} slot {i} is past its table of {len}"
    );
    i as usize
}

/// A byte count plus one, as the old `lbu` + `addiu` + `sb` did.
fn bump(count: i8) -> i8 {
    (count as u8).wrapping_add(1) as i8
}

// --- Accessors for readers outside the SND files. ----------------------------------------------

/// `sndgs.incritical` (+0x176): the lock depth (`SND_Lock` / `SND_Unlock`, `SND_IopShutdown`,
/// the front end's audio lock).
pub fn lock_depth(c: &mut Cpu) -> u8 {
    snd(c).driver.lock_depth
}

/// Store the lock depth (+0x176).
pub fn set_lock_depth(c: &mut Cpu, depth: u8) {
    snd(c).driver.lock_depth = depth;
}

/// The two lock hooks (`gMutexLockFn`, `gMutexUnlockFn`): guest functions `SND_Lock` and
/// `SND_Unlock` call.
pub fn lock_hooks(c: &mut Cpu) -> (u32, u32) {
    let d = &snd(c).driver;
    (d.lock_hook, d.unlock_hook)
}

/// Store the two lock hooks.
pub fn set_lock_hooks(c: &mut Cpu, lock: u32, unlock: u32) {
    let d = &mut snd(c).driver;
    d.lock_hook = lock;
    d.unlock_hook = unlock;
}

/// One more sound update (`sndgs.updatetick`, +0x1c0): what [`vblank_handler`] counts, for the
/// game's own VBlank handler.
pub fn bump_vblank_counter(c: &mut Cpu) {
    let d = &mut snd(c).driver;
    d.update_tick = d.update_tick.wrapping_add(1);
}

/// `sndgs.updatetick` (+0x1c0).
pub fn update_tick(c: &mut Cpu) -> u32 {
    snd(c).driver.update_tick
}

/// `sndgs.audiotick` (+0x180): the 100 Hz tick counter (`SND_IopShutdown` waits on it).
pub fn audio_tick(c: &mut Cpu) -> u32 {
    snd(c).driver.audio_tick
}

/// Store the audio tick (+0x180).
pub fn set_audio_tick(c: &mut Cpu, tick: u32) {
    snd(c).driver.audio_tick = tick;
}

/// The update period in ms (+0x1c4).
pub fn update_period_ms(c: &mut Cpu) -> FpuF32 {
    snd(c).driver.update_period_ms
}

/// Store the update period in ms (+0x1c4; `SND_IopInit`: 20, 16.68 or 10.67).
pub fn set_update_period_ms(c: &mut Cpu, ms: FpuF32) {
    snd(c).driver.update_period_ms = ms;
}

// --- Callback tables. --------------------------------------------------------------------------

/// `void SND_AddTickCallback(void (*cb)())` (0x3b5910): append `cb` to the per-tick callback
/// table (`Driver::tick_callbacks`), only when the subsystem is installed. The slot is the
/// signed byte count (`lb`), the new count the unsigned one plus one.
pub fn add_tick_callback(c: &mut Cpu, cb: u32) {
    let d = &mut snd(c).driver;
    if d.installed == 0 {
        return;
    }
    let i = slot(
        d.tick_callback_count.into(),
        d.tick_callbacks.len(),
        "tick callback",
    );
    d.tick_callbacks[i] = cb;
    d.tick_callback_count = bump(d.tick_callback_count);
}

/// `void SND_AddEventCallback(void (*cb)())` (0x3b5a28): as [`add_tick_callback`], for the
/// event (user-data) callback table (`Driver::event_callbacks`).
pub fn add_event_callback(c: &mut Cpu, cb: u32) {
    let d = &mut snd(c).driver;
    if d.installed == 0 {
        return;
    }
    let i = slot(
        d.event_callback_count.into(),
        d.event_callbacks.len(),
        "event callback",
    );
    d.event_callbacks[i] = cb;
    d.event_callback_count = bump(d.event_callback_count);
}

/// `void SND_AddServiceCallback(void (*client)())` (0x3c6018): append `client` to the service
/// callback table (`Driver::service_callbacks`; not checked for installed). The slot is the
/// signed byte count (`lb`), the new count the unsigned one plus one.
pub fn add_service_callback(c: &mut Cpu, client: u32) {
    let d = &mut snd(c).driver;
    let i = slot(
        d.service_callback_count.into(),
        d.service_callbacks.len(),
        "service callback",
    );
    d.service_callbacks[i] = client;
    d.service_callback_count = bump(d.service_callback_count);
}

/// `void SND_RemoveTickCallback(void (*cb)())` (0x3b5948): remove `cb` from the per-tick callback
/// table (under the sound lock, when installed), shifting the later entries down.
pub fn remove_tick_callback(c: &mut Cpu, cb: u32) -> R<()> {
    if snd(c).driver.installed == 0 {
        return Ok(());
    }
    gcall(c, k::LOCK, NO_ARGS)?;
    let d = &mut snd(c).driver;
    let len = d.tick_callbacks.len();
    if d.tick_callback_count > 0 {
        let mut i = 0i32;
        loop {
            if d.tick_callbacks[slot(i, len, "tick callback")] == cb {
                let count = (d.tick_callback_count as u8).wrapping_sub(1) as i8;
                d.tick_callback_count = count;
                if i < i32::from(count) {
                    loop {
                        let next = d.tick_callbacks[slot(i + 1, len, "tick callback")];
                        d.tick_callbacks[slot(i, len, "tick callback")] = next;
                        i += 1;
                        if i >= i32::from(d.tick_callback_count) {
                            break;
                        }
                    }
                }
                break;
            }
            let count = i32::from(d.tick_callback_count);
            i += 1;
            if i >= count {
                break;
            }
        }
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(())
}

/// `void SND_RunChangeCallbacks()` (0x3b54e0): when the update counter
/// (`Driver::update_tick`) moved since the last call (`Driver::change_seen`), remember it
/// and call every registered callback (`node->fn(node->arg)`, guest nodes `{next, ?, fn, arg}`
/// from `Driver::change_callbacks`).
pub fn run_change_callbacks(c: &mut Cpu) -> R<()> {
    let d = &mut snd(c).driver;
    let count = d.update_tick;
    if count == d.change_seen {
        return Ok(());
    }
    let mut node = d.change_callbacks;
    d.change_seen = count;
    while node != 0 {
        let f = rd32(c, node.wrapping_add(8));
        let arg = rd32(c, node.wrapping_add(0xc));
        gcall(c, f, [arg])?;
        node = rd32(c, node);
    }
    Ok(())
}

/// `void SND_RunServiceCallbacks(void)` (0x3c60e0): when installed, call each registered service
/// callback in order (the count is re-read after every call).
pub fn run_service_callbacks(c: &mut Cpu) -> R<()> {
    let d = snd(c).driver;
    if d.installed == 0 || d.service_callback_count <= 0 {
        return Ok(());
    }
    let mut i = 0i32;
    loop {
        let f = {
            let d = &snd(c).driver;
            d.service_callbacks[slot(i, d.service_callbacks.len(), "service callback")]
        };
        i += 1;
        gcall(c, f, NO_ARGS)?;
        if i >= i32::from(snd(c).driver.service_callback_count) {
            return Ok(());
        }
    }
}

/// `int SND_TimerServiceCallback()` (0x3b5450): the sound timer's service tick: run the service
/// callbacks (`SND_RunServiceCallbacks`, by address), return 0.
pub fn timer_service_callback(c: &mut Cpu) -> R<u32> {
    gcall(c, k::RUN_SERVICE_CALLBACKS, NO_ARGS)?;
    Ok(0)
}

/// `int SND_VBlankHandler(void)` (0x3c1980): the sound library's VBlank interrupt handler. Counts
/// one more update (`Driver::update_tick`) and re-enables interrupts (as the old body did).
/// Returns 0.
pub fn vblank_handler(c: &mut Cpu) -> u32 {
    bump_vblank_counter(c);
    c.ei();
    0
}

// --- Sound heap. -------------------------------------------------------------------------------

/// `void SND_MemClampBlock(uint* addr, uint* size)` (0x3b5ba0): clamp `*size` so that
/// `*addr + *size` does not pass the heap's free end (`heap + 0xc`).
pub fn mem_clamp_block(c: &mut Cpu, addr_at: u32, size_at: u32) {
    let addr = rd32(c, addr_at);
    let heap = rd32(c, HEAP_PTR);
    let size = rd32(c, size_at);
    let limit = rd32(c, heap.wrapping_add(0xc));
    if let Some(size) = clamped_size(addr, size, limit) {
        wr32(c, size_at, size);
    }
}

/// [`mem_clamp_block`] for a block the caller holds: the size it leaves.
pub(crate) fn mem_clamp_block_value(c: &mut Cpu, addr: u32, size: u32) -> u32 {
    let heap = rd32(c, HEAP_PTR);
    let limit = rd32(c, heap.wrapping_add(0xc));
    clamped_size(addr, size, limit).unwrap_or(size)
}

/// The smaller size of a block that passes `limit`; `None` when it does not.
fn clamped_size(addr: u32, size: u32, limit: u32) -> Option<u32> {
    (limit < addr.wrapping_add(size)).then(|| limit.wrapping_sub(addr))
}

/// `void SND_MemInitHeap(uintptr_t base, uint size)` (0x3b5bd0): carve the heap state out of
/// `[base, base + size)`: the record table pointer (`+4`, from the end), the data start
/// (`+0`, 16-byte aligned after the 0x18 byte header), the free end (`+0xc`) and the low-water
/// mark (`+0x10`); `base + 8` keeps the size. The heap header pointer (`sndgs + 0x234`) stays
/// guest memory.
pub fn mem_init_heap(c: &mut Cpu, base: u32, size: u32) {
    wr32(c, HEAP_PTR, base);
    wr32(c, base.wrapping_add(8), size);
    wr32(
        c,
        base.wrapping_add(4),
        base.wrapping_add(size).wrapping_sub(8),
    );
    wr32(
        c,
        base,
        base.wrapping_add(0x18).wrapping_add(0xf) & 0xffff_fff0,
    );
    let lowmark = size.wrapping_sub(0xf);
    wr32(c, base.wrapping_add(0xc), lowmark.wrapping_sub(0x20));
    wr32(c, base.wrapping_add(0x10), lowmark);
}

// --- Configuration. ----------------------------------------------------------------------------

/// The bytes of the options record (`SndOptions`).
pub const CONFIG_SIZE: usize = 0xd4;

/// `int SND_GetConfig(SndOptions* out)` (0x3b4dd8): on the first call load the default options
/// (`SND_SetDefaultConfig`: the platform capabilities word, cached in `Driver::caps`), set a
/// few (16 bank slots, heap threshold 90, equal-priority stealing, update period -1.0) and save
/// a copy of the settings (`prev_set`); then copy the 0xd4-byte options record (the typed
/// [`SndOptions`]) to `out`. Returns the capabilities word.
pub fn get_config(c: &mut Cpu, out: u32) -> R<u32> {
    let options = options(c)?;
    for (at, byte) in (out..).zip(options.to_bytes()) {
        c.sb(at, byte.into());
    }
    Ok(snd(c).driver.caps)
}

/// [`get_config`] for typed callers, who get the record as a value.
pub fn options(c: &mut Cpu) -> R<SndOptions> {
    load_default_config(c)?;
    Ok(read_settings(c, |s| s.options))
}

/// [`options`] as the record's guest bytes.
pub fn config_value(c: &mut Cpu) -> R<[u8; CONFIG_SIZE]> {
    Ok(options(c)?.to_bytes())
}

/// The first use of the options record (`Driver::got_caps` clear) adopts the settings and
/// sets them to the defaults.
fn load_default_config(c: &mut Cpu) -> R<()> {
    if snd(c).driver.got_caps == 0 {
        snd_state::adopt(c);
        let caps = gcall(c, k::SET_DEFAULT_CONFIG, NO_ARGS)?;
        let d = &mut snd(c).driver;
        d.caps = caps;
        d.got_caps = 1;
        with_settings(c, |s| {
            let set = &mut s.options.set;
            set.max_banks = 0x10;
            set.snd_heap_threshold = 0x5a;
            set.steal_equal_priority_voices = 1;
            // -1.0: the VBlank paces the driver.
            set.update_period = f32::from_bits(0xbf80_0000);
            s.prev_set = s.options.set;
        });
    }
    Ok(())
}

/// `int SND_SetConfig(const SndOptions* cfg)` (0x3b4fc0): take the settings and the callbacks
/// (`cfg + 0x20 .. + 0xd4`) into the typed options, apply them (`SND_ApplyConfig`) and save a
/// copy of the applied settings (`prev_set`). Returns 0.
pub fn set_config(c: &mut Cpu, cfg: u32) -> R<u32> {
    const FROM: usize = 0x20;
    let mut given = [0u8; CONFIG_SIZE - FROM];
    for (at, byte) in (cfg.wrapping_add(FROM as u32)..).zip(given.iter_mut()) {
        *byte = c.lbu(at) as u8;
    }
    with_settings(c, |s| {
        let mut bytes = s.options.to_bytes();
        bytes[FROM..].copy_from_slice(&given);
        s.options = SndOptions::from_bytes(&bytes);
    });
    gcall(c, k::APPLY_CONFIG, NO_ARGS)?;
    with_settings(c, |s| s.prev_set = s.options.set);
    Ok(0)
}

/// `int SND_SetDefaultConfig(void)` (0x3c0c90): fill the platform part of the default sound
/// options (24 to 48 kHz, one to five output channels, 0x20 / 0x10 / 0x30 voices at most, six
/// render modes; defaults 48 kHz stereo, S/PDIF mode 1, 8 + 8 + 0x30 voices, 8 streams,
/// resample quality 25, the speaker layouts of one to five channels, the IOP module path read
/// from `0x44dd3c`). Straight-line stores; returns 0.
pub fn set_default_config(c: &mut Cpu) -> u32 {
    let path = rd32(c, k::MODULE_PATH);
    with_settings(c, |s| {
        let cap = &mut s.options.cap;
        cap.output_rate_min = 24_000;
        cap.output_rate_max = 48_000;
        cap.output_channels_min = 1;
        cap.output_channels_max = 5;
        cap.voices_max = [0x20, 0x10, 0x30];
        cap.unk_0c = 0;
        cap.num_render_modes = 6;
        cap.render_mode = [0x28, 0x24, 0x120, 0x48, 0x44, 0x140];
        let set = &mut s.options.set;
        set.output_rate = 48_000;
        set.output_rate_iop_cpu = 48_000;
        set.voices_main_cpu = 8;
        set.voices_iop_cpu = 8;
        set.voices_spu = 0x30;
        set.use_eax = 0;
        set.load_iop_modules = 1;
        set.resample_quality = 0x19;
        set.iop_cpu_resample_quality = 0x19;
        set.route_main_cpu_fx_to_iop_cpu = 0;
        set.max_streams = 8;
        set.output_channels = 2;
        set.output_spdif_mode = 1;
        set.num_render_modes = 3;
        set.render_mode[..3].copy_from_slice(&[0x28, 0x24, 0x120]);
        set.iop_module_path = path;
        // The speaker angles of one to five speakers (row n: n + 1 of them).
        let rows = &mut set.virtual_speakers;
        rows[0][0] = 0;
        rows[1][..2].copy_from_slice(&[0x4000, 0xc000]);
        rows[2][..3].copy_from_slice(&[0x2aaa, 0x8000, 0xd555]);
        rows[3][..4].copy_from_slice(&[0x2000, 0x6000, 0xa000, 0xe000]);
        rows[4][..5].copy_from_slice(&[0, 0x2000, 0x6000, 0xa000, 0xe000]);
    });
    0
}

/// A requested sample rate snapped up to 24, 36 or 48 kHz.
fn snap_rate(v: u32) -> u32 {
    if v <= 24000 {
        24000
    } else if v <= 36000 {
        36000
    } else {
        48000
    }
}

/// `int SND_ApplyConfig(void)` (0x3c0e28): validate and apply the requested sound settings
/// (copied first). When the system is installed the saved settings (`prev_set`) are put back
/// first and a changed S/PDIF mode returns 0 at once. Sample rates snap to 24, 36 or 48 kHz;
/// S/PDIF bit 2 forces the SPU voice count to 0x18 and four or more channels, bit 1 at most two
/// channels (and no LFE); the DTS quality, channel count (with the LFE only at five channels),
/// the voice counts and the stream count are clamped to the platform capabilities; the resample
/// quality goes to the EE mixer (`SND_EeMixerSetMode`); a fast-RAM address is aligned up to 16
/// (size less 16). Installed: the resample qualities are stored (the IOP one also into the IOP
/// voice block, guest), and when the channel count changed every live master channel is
/// re-panned (`SND_ChannelApplyPan`). Otherwise `Driver::channel_count` becomes the sum of
/// the voice counts and the settings are stored. Returns 0.
pub fn apply_config(c: &mut Cpu) -> R<u32> {
    let mut q = read_set(c, |s| *s);
    if snd(c).driver.installed != 0 {
        let applied = with_settings(c, |s| {
            s.options.set = s.prev_set;
            s.prev_set.output_spdif_mode
        });
        if applied != q.output_spdif_mode {
            return Ok(0);
        }
    }
    q.output_rate = snap_rate(q.output_rate.into()) as u16;
    q.output_rate_iop_cpu = snap_rate(q.output_rate_iop_cpu.into()) as u16;
    if q.output_spdif_mode & 2 != 0 {
        q.voices_spu = 0x18;
        if q.output_channels < 4 {
            q.output_channels = 4;
        }
    }
    if q.output_spdif_mode & 1 != 0 {
        if q.output_channels >= 3 {
            q.output_channels = 2;
        }
        q.output_lfe = 0;
    }
    if q.dts_quality >= 0x65 {
        q.dts_quality = 0x64;
    }
    let cap = read_settings(c, |s| s.options.cap);
    if q.output_channels < cap.output_channels_min {
        q.output_channels = cap.output_channels_min;
    } else if cap.output_channels_max < q.output_channels {
        q.output_channels = cap.output_channels_max;
    }
    q.output_lfe = (q.output_channels == 5) as u8;
    let voices = [
        &mut q.voices_main_cpu,
        &mut q.voices_iop_cpu,
        &mut q.voices_spu,
    ];
    for (v, max) in voices.into_iter().zip(cap.voices_max) {
        if max < *v {
            *v = max;
        }
    }
    if q.max_streams >= 0x21 {
        q.max_streams = 0x20;
    }
    crate::snd_ee::call_mixer_set_mode(c, u32::from(q.resample_quality))?;
    if read_set(c, |s| s.fast_ram_addr) != 0 && q.fast_ram_addr & 0xf != 0 {
        q.fast_ram_addr = (q.fast_ram_addr.wrapping_add(0xf) >> 4) << 4;
        q.fast_ram_size = q.fast_ram_size.wrapping_sub(0x10);
    }
    if snd(c).driver.installed != 0 {
        with_set(c, |s| {
            s.resample_quality = q.resample_quality;
            s.iop_cpu_resample_quality = q.iop_cpu_resample_quality;
        });
        let block = rd32(c, k::VOICE_BLOCK);
        wr8(
            c,
            block.wrapping_add(0x13),
            q.iop_cpu_resample_quality.into(),
        );
        if read_settings(c, |s| s.prev_set.output_channels) != q.output_channels {
            let count = snd(c).driver.channel_count;
            with_set(c, |s| s.output_channels = q.output_channels);
            if count > 0 {
                let mut i = 0u32;
                loop {
                    let ch = snd(c).channels[i as usize];
                    if ch.status == Channel::STATUS_PLAYING && ch.master < 0 {
                        crate::snd::call_channel_apply_pan(c, i)?;
                    }
                    i += 1;
                    if i as i32 >= i32::from(snd(c).driver.channel_count) {
                        break;
                    }
                }
            }
        }
        return Ok(0);
    }
    let channels = u32::from(q.voices_main_cpu) + u32::from(q.voices_iop_cpu);
    snd(c).driver.channel_count = (channels + u32::from(q.voices_spu)) as u16 as i16;
    with_set(c, |s| *s = q);
    Ok(0)
}

// --- Init, timer service, master volume. -------------------------------------------------------

/// The mixer's speaker angles `SND_Init` stores (`sndgs + 0x304 .. + 0x326`): `(row, k, angle)`
/// of `Driver::azimuths` (row `n - 1` is an `n`-channel source), in the old store order.
const INIT_AZIMUTHS: [(usize, usize, u16); 15] = [
    (5, 0, 0xe000),
    (5, 2, 0x2000),
    (5, 3, 0xa000),
    (5, 4, 0x6000),
    (5, 5, 0),
    (3, 0, 0xe000),
    (3, 1, 0x2000),
    (3, 2, 0xa000),
    (3, 3, 0x6000),
    (4, 0, 0xe000),
    (4, 1, 0),
    (4, 2, 0x2000),
    (4, 3, 0xa000),
    (4, 4, 0x6000),
    (5, 1, 0),
];

/// `int SND_Init(void* heap, int size)` (0x3b5158): initialise the sound library once: clear and
/// set up the heap, load the default configuration when no channels are configured, seed the
/// random generator, create the mutex, make the channel table (`Driver::channel_count`
/// records) and the bank table (`maxbanks` slots), bring up the IOP side, and set up the mixer
/// angles and pan tables. Returns 0 (also when already installed) or the failing configuration
/// or IOP result.
pub fn init(c: &mut Cpu, heap: u32, size: u32) -> R<u32> {
    wr8(c, k::INIT_BYTE, 0x53);
    if snd(c).driver.installed != 0 {
        return Ok(0);
    }
    snd_state::adopt(c);
    crate::snd::state::guard_moved_ranges(c);
    ssx3_game_libc::mem::call_memset(c, heap, 0, size)?;
    call_mem_init_heap(c, heap, size)?;
    if snd(c).driver.channel_count == 0 {
        // The options record is the start of the state block: lent to the two.
        let record = CONFIG_SIZE as u32;
        let r = c.lend_span(STATE, record, |c| call_get_config(c, STATE))?;
        if (r as i32) < 0 {
            return Ok(r);
        }
        c.lend_span(STATE, record, |c| call_set_config(c, STATE))?;
    }
    let seed = read_set(c, |s| s.random_seed);
    crate::snd::call_random_seed(c, seed)?;
    gcall(c, k::MUTEX_INIT, NO_ARGS)?;
    snd(c).driver.installed = 1;
    gcall(c, k::LOCK, NO_ARGS)?;
    // The tables the old body took from the SND heap (zeroed by the memset above).
    let channels = snd(c).driver.channel_count.max(0) as usize;
    let banks = max_banks(c) as usize;
    {
        let s = snd(c);
        s.channels = vec![Channel::default(); channels];
        s.banks = vec![BankSlot::default(); banks];
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    {
        let d = &mut snd(c).driver;
        d.server_tick = 0;
        d.master_volume = 0x7f;
        d.audio_tick = 0;
        d.event_callback_count = 0;
        d.tick_callback_count = 0;
        d.service_callback_count = 0;
    }
    let r = gcall(c, k::IOP_INIT, NO_ARGS)?;
    if (r as i32) < 0 {
        gcall(c, k::IOP_SHUTDOWN, NO_ARGS)?;
        gcall(c, k::MUTEX_DELETE, NO_ARGS)?;
        snd(c).driver.installed = 0;
        return Ok(r);
    }
    let (a, b) = if output_channels(c) == 2 {
        (0xc000, 0x4000)
    } else {
        (0xe000, 0x2000)
    };
    // The three-speaker row of the options, then the fixed ladders.
    let row = read_set(c, |s| s.virtual_speakers[2]);
    let d = &mut snd(c).driver;
    d.azimuths[1][1] = b;
    d.azimuths[1][0] = a;
    d.azimuths[2][0] = row[2];
    d.azimuths[2][1] = row[0];
    d.azimuths[2][2] = row[1];
    for (row, col, v) in INIT_AZIMUTHS {
        d.azimuths[row][col] = v;
    }
    gcall(c, k::INIT_PAN_TABLES, NO_ARGS)?;
    Ok(0)
}

/// `int SND_StartTimerService(void)` (0x3b5478): install the abort-message handler, register the
/// sound system task once (`SYNCTASK_add(SND_TimerServiceCallback, 0, 1)`,
/// `Driver::systask_added`) and the exit handler. Returns 0.
pub fn start_timer_service(c: &mut Cpu) -> R<u32> {
    with_settings(c, |s| s.options.vec.abort_msg = k::ABORT_MSG);
    if snd(c).driver.systask_added == 0 {
        crate::ealib::call_adapt_timer_add_callback(c, k::TIMER_SERVICE, 0, 1)?;
        snd(c).driver.systask_added = 1;
    }
    gcall(c, k::REAL_ADDEXIT, [k::EXIT_HANDLER])?;
    Ok(0)
}

/// `void SND_SetMasterVolume(int volume)` (0x3b8160): under the sound lock, store the master
/// volume byte (`Driver::master_volume`) and recompute and apply the volume of every playing
/// channel whose handle is not negative.
pub fn set_master_volume(c: &mut Cpu, volume: u32) -> R<()> {
    gcall(c, k::LOCK, NO_ARGS)?;
    let count = {
        let d = &mut snd(c).driver;
        d.master_volume = volume as i8;
        d.channel_count
    };
    if count > 0 {
        let mut i = 0u32;
        loop {
            let ch = snd(c).channels[i as usize];
            if ch.status == Channel::STATUS_PLAYING && ch.handle >= 0 {
                crate::snd_handles::call_channel_calc_volume(c, i)?;
                crate::snd::call_channel_apply_volume(c, i)?;
            }
            i += 1;
            if i as i32 >= i32::from(snd(c).driver.channel_count) {
                break;
            }
        }
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_add_tick_callback(c: &mut Cpu) {
    adapt(c, e_add_tick_callback)
}

fn e_add_tick_callback(c: &mut Cpu, a: &Args) -> Done {
    add_tick_callback(c, a.w(0));
    Ok(Out::VOID)
}

fn a_add_event_callback(c: &mut Cpu) {
    adapt(c, e_add_event_callback)
}

fn e_add_event_callback(c: &mut Cpu, a: &Args) -> Done {
    add_event_callback(c, a.w(0));
    Ok(Out::VOID)
}

fn a_mem_clamp_block(c: &mut Cpu) {
    adapt(c, e_mem_clamp_block)
}

fn e_mem_clamp_block(c: &mut Cpu, a: &Args) -> Done {
    mem_clamp_block(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_mem_init_heap(c: &mut Cpu) {
    adapt(c, e_mem_init_heap)
}

fn e_mem_init_heap(c: &mut Cpu, a: &Args) -> Done {
    mem_init_heap(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_run_change_callbacks(c: &mut Cpu) {
    adapt(c, e_run_change_callbacks)
}

fn e_run_change_callbacks(c: &mut Cpu, _: &Args) -> Done {
    run_change_callbacks(c)?;
    Ok(Out::VOID)
}

fn a_run_service_callbacks(c: &mut Cpu) {
    adapt(c, e_run_service_callbacks)
}

fn e_run_service_callbacks(c: &mut Cpu, _: &Args) -> Done {
    run_service_callbacks(c)?;
    Ok(Out::VOID)
}

fn a_timer_service_callback(c: &mut Cpu) {
    adapt(c, e_timer_service_callback)
}

fn e_timer_service_callback(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(timer_service_callback(c)?))
}

fn a_get_config(c: &mut Cpu) {
    adapt(c, e_get_config)
}

fn e_get_config(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config(c, a.w(0))?))
}

fn a_set_config(c: &mut Cpu) {
    adapt(c, e_set_config)
}

fn e_set_config(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config(c, a.w(0))?))
}

fn a_init(c: &mut Cpu) {
    adapt(c, e_init)
}

fn e_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init(c, a.w(0), a.w(1))?))
}

fn a_start_timer_service(c: &mut Cpu) {
    adapt(c, e_start_timer_service)
}

fn e_start_timer_service(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(start_timer_service(c)?))
}

fn a_remove_tick_callback(c: &mut Cpu) {
    adapt(c, e_remove_tick_callback)
}

fn e_remove_tick_callback(c: &mut Cpu, a: &Args) -> Done {
    remove_tick_callback(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_master_volume(c: &mut Cpu) {
    adapt(c, e_set_master_volume)
}

fn e_set_master_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_master_volume(c, a.w(0)).map(|_| 0)?))
}

fn a_set_default_config(c: &mut Cpu) {
    adapt(c, e_set_default_config)
}

fn e_set_default_config(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(set_default_config(c)))
}

fn a_apply_config(c: &mut Cpu) {
    adapt(c, e_apply_config)
}

fn e_apply_config(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(apply_config(c)?))
}

fn a_vblank_handler(c: &mut Cpu) {
    adapt(c, e_vblank_handler)
}

fn e_vblank_handler(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(vblank_handler(c)))
}

fn a_add_service_callback(c: &mut Cpu) {
    adapt(c, e_add_service_callback)
}

fn e_add_service_callback(c: &mut Cpu, a: &Args) -> Done {
    add_service_callback(c, a.w(0));
    Ok(Out::VOID)
}

// --- Direct calls. -----------------------------------------------------------------------------

/// SND_GetConfig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_config(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b4dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_config)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = get_config(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetConfig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_config(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b4fc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_config)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = set_config(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_AddTickCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_tick_callback(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_tick_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        add_tick_callback(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RemoveTickCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_tick_callback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_tick_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = remove_tick_callback(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_MemInitHeap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_init_heap(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_init_heap)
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
        mem_init_heap(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_AddServiceCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_service_callback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_service_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        add_service_callback(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init)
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
        let ra = c.g[RA][0];
        let r = init(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5910, a_add_tick_callback, "SND_AddTickCallback"),
    (0x003b_5a28, a_add_event_callback, "SND_AddEventCallback"),
    (0x003b_5ba0, a_mem_clamp_block, "SND_MemClampBlock"),
    (0x003b_5bd0, a_mem_init_heap, "SND_MemInitHeap"),
    (
        0x003b_54e0,
        a_run_change_callbacks,
        "SND_RunChangeCallbacks",
    ),
    (
        0x003c_60e0,
        a_run_service_callbacks,
        "SND_RunServiceCallbacks",
    ),
    (
        0x003b_5450,
        a_timer_service_callback,
        "SND_TimerServiceCallback",
    ),
    (0x003b_4dd8, a_get_config, "SND_GetConfig"),
    (0x003b_4fc0, a_set_config, "SND_SetConfig"),
    (0x003b_5158, a_init, "SND_Init"),
    (0x003b_5478, a_start_timer_service, "SND_StartTimerService"),
    (
        0x003b_5948,
        a_remove_tick_callback,
        "SND_RemoveTickCallback",
    ),
    (0x003b_8160, a_set_master_volume, "SND_SetMasterVolume"),
    (0x003c_0c90, a_set_default_config, "SND_SetDefaultConfig"),
    (0x003c_0e28, a_apply_config, "SND_ApplyConfig"),
    (0x003c_1980, a_vblank_handler, "SND_VBlankHandler"),
    (
        0x003c_6018,
        a_add_service_callback,
        "SND_AddServiceCallback",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callbacks_append_only_when_installed() {
        let mut c = Cpu::detached();
        add_tick_callback(&mut c, 0x10);
        add_event_callback(&mut c, 0x20);
        assert_eq!(snd(&mut c).driver.tick_callback_count, 0);
        assert_eq!(snd(&mut c).driver.event_callback_count, 0);
        snd(&mut c).driver.installed = 1;
        add_tick_callback(&mut c, 0x10);
        add_tick_callback(&mut c, 0x14);
        add_event_callback(&mut c, 0x20);
        let d = snd(&mut c).driver;
        assert_eq!(d.tick_callback_count, 2);
        assert_eq!(&d.tick_callbacks[..3], &[0x10, 0x14, 0]);
        assert_eq!(d.event_callback_count, 1);
        assert_eq!(d.event_callbacks[0], 0x20);
    }

    #[test]
    fn service_callbacks_append_without_install() {
        let mut c = Cpu::detached();
        add_service_callback(&mut c, 0x30);
        add_service_callback(&mut c, 0x34);
        let d = snd(&mut c).driver;
        assert_eq!(d.service_callback_count, 2);
        assert_eq!(&d.service_callbacks[..2], &[0x30, 0x34]);
    }

    #[test]
    #[should_panic(expected = "past its table")]
    fn a_seventh_tick_callback_panics() {
        let mut c = Cpu::detached();
        snd(&mut c).driver.installed = 1;
        for i in 0..7 {
            add_tick_callback(&mut c, i);
        }
    }

    #[test]
    fn the_vblank_handler_counts_updates() {
        let mut c = Cpu::detached();
        snd(&mut c).driver.update_tick = u32::MAX;
        assert_eq!(vblank_handler(&mut c), 0);
        assert_eq!(update_tick(&mut c), 0);
        bump_vblank_counter(&mut c);
        assert_eq!(update_tick(&mut c), 1);
    }

    #[test]
    fn accessors_reach_the_driver_fields() {
        let mut c = Cpu::detached();
        assert_eq!(lock_hooks(&mut c), (0x003b_5860, 0x003b_5880));
        set_lock_depth(&mut c, 3);
        assert_eq!(lock_depth(&mut c), 3);
        set_audio_tick(&mut c, 0x100);
        assert_eq!(audio_tick(&mut c), 0x100);
        set_update_period_ms(&mut c, FpuF32(0x412a_aaab));
        assert_eq!(update_period_ms(&mut c), FpuF32(0x412a_aaab));
        assert_eq!(snd(&mut c).driver.update_period_ms, FpuF32(0x412a_aaab));
    }

    #[test]
    fn rates_snap_up_and_blocks_clamp_at_the_limit() {
        assert_eq!(snap_rate(0), 24000);
        assert_eq!(snap_rate(24000), 24000);
        assert_eq!(snap_rate(24001), 36000);
        assert_eq!(snap_rate(36001), 48000);
        assert_eq!(clamped_size(0x100, 0x20, 0x200), None);
        assert_eq!(clamped_size(0x100, 0x200, 0x200), Some(0x100));
    }

    #[test]
    fn init_angles_land_where_the_old_offsets_were() {
        // `sndgs + off` is `azimuths[(off - 0x2e0) / 0xc][((off - 0x2e0) % 0xc) / 2]`.
        let offsets = [
            0x31c, 0x320, 0x322, 0x324, 0x326, 0x304, 0x306, 0x308, 0x30a, 0x310, 0x312, 0x314,
            0x316, 0x318, 0x31e,
        ];
        for (off, (r, k, _)) in offsets.into_iter().zip(INIT_AZIMUTHS) {
            let d = off - 0x2e0;
            assert_eq!((d / 0xc, (d % 0xc) / 2), (r, k), "offset {off:#x}");
        }
    }
}

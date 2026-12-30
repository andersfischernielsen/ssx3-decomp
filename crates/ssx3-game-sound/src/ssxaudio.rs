//! `src/sound/ssxaudio.cpp`: the `SSXAudioSystem` entry points, volumes, channel gains, fade
//! state and the 3D pan transform, as typed native Rust (cluster n20, list
//! `list-n20-sound-ssxaudio-1`).
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields are
//! read and written through `read_audio`/`with_audio`; its five virtual-base pointers are typed
//! words (`ssx3_game_base::vbase`, read through [`sound_object`]); the vptrs stay guest bytes.
//! Calls into functions not typed here (and calls to the sibling typed functions in this file,
//! so the call logs match) are `gcall`s by address.
//!
//! Floats: the FPU arithmetic goes through [`FpuF32`] in the old instruction order; the VU0
//! macro-mode transform of [`ssx_audio_system_compute_3d_pan`] is reproduced lane by lane with
//! [`VuF32`]. `.lit4` constants are read through `gp` as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, stack frames and their saves, the event back-edge of
//! the fixed 0..17 bank loop, VU0/FPR residue and the stale argument registers the old bodies left
//! for callees that do not read them. Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use crate::sound_state::{BankMonitorInstance, instance_source};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, Rider, read_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const AUDIO_SYSTEM_CTOR: u32 = 0x0028_4c68;
const SOUND_MANAGER_REF_STOPALL: u32 = 0x002a_df80;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const IS_TRACK_GROUP_2_EVENT: u32 = 0x002a_4168;
const IS_TRACK_GROUP_3_EVENT: u32 = 0x002a_41d8;
const IS_EVENT_MODE_4: u32 = 0x002a_4040;
const IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const TRACK_SOUND: u32 = 0x0029_5628;
const SSX_AUDIO_SYSTEM_GET_APP: u32 = 0x0028_b1c0;
const MATH_ATAN: u32 = 0x0031_c228;

// --- Helpers. ----------------------------------------------------------------------------------

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    Addr(a).read_fpu(c)
}

/// A float of the typed audio system, bit for bit.
fn fpu(v: f32) -> FpuF32 {
    FpuF32(v.to_bits())
}

/// A [`FpuF32`] as the typed audio system's float field.
fn field_f32(v: FpuF32) -> f32 {
    f32::from_bits(v.0)
}

/// The music system's `cStreamSys` of the audio system at `sys` (`cMusicSys::_vb$10cStreamSys`).
fn music_streams(c: &mut Cpu, sys: u32) -> u32 {
    audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE)
}

/// The sound object of the audio system at `sys` (its `cBankManager`), through both virtual-base
/// words: the music system's `cStreamSys`, then that one's `_vb$12cBankManager`.
fn sound_object(c: &mut Cpu, sys: u32) -> u32 {
    let streams = music_streams(c, sys);
    vbase(c, streams)
}

/// A `.lit4` float at `gp + off`.
fn gp_lit(c: &mut Cpu, off: i32) -> FpuF32 {
    rdf(c, gp(c).wrapping_add(off as u32))
}

/// Call `target` with `args`, returning its whole 64-bit `v0`.
fn call_v0(c: &mut Cpu, target: u32, args: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_v0_64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SSXAudioSystem_Create / Destroy / SetOutputMode / SetMode. -------------------------------

/// Debug aid: `SSX3_GAME_SPEAKERS` (`mono`, `stereo`, `surround`, `dts`) is the speaker mode
/// the game's first audio system starts with, whatever the saved option says (a later change in
/// the options menu applies as usual). The mode as `SetOutputMode` takes it.
fn first_speaker_mode() -> Option<u32> {
    static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mode = match ssx3_core::config::var("SSX3_GAME_SPEAKERS")?.as_str() {
        "mono" => 0,
        "stereo" => 1,
        "surround" => 2,
        "dts" => 3,
        other => panic!("SSX3_GAME_SPEAKERS={other}: mono, stereo, surround or dts"),
    };
    (!TAKEN.swap(true, std::sync::atomic::Ordering::Relaxed)).then_some(mode)
}

/// `SSXAudioSystem_Create` (0x284bb0): lazily allocate and construct the sound system singleton
/// (`gp + 0x410`, capturing the constructor's `v0`), then install the bank monitor tick callback.
/// `speakers` is the caller's speaker mode, passed on to the constructor.
pub fn ssx_audio_system_create(c: &mut Cpu, speakers: u32) -> R<()> {
    let incoming = first_speaker_mode().unwrap_or(speakers);
    let singleton = gp(c).wrapping_add(0x410);
    if rd32(c, singleton) == 0 {
        let alloc = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            0x7780,
            0x0048_28b0,
            0x8000_0400,
            0,
        )?;
        // The audio system is typed from its allocation on, so its constructors write the
        // typed fields (adopting after them made each of their typed writes a whole-struct
        // fallback view).
        if alloc as u32 != 0 {
            c.object::<SsxAudio>(alloc as u32);
        }
        c.state::<ssx3_game_base::audio::Building>().0 = alloc as u32;
        let built = gcall(c, AUDIO_SYSTEM_CTOR, [alloc, 1, 0x1c, 3, incoming]);
        c.state::<ssx3_game_base::audio::Building>().0 = 0;
        let built = built?;
        c.sw(singleton, built as u64);
    }
    let sound = rd32(c, singleton);
    let _monitor = sound_object(c, sound);
    crate::bankmonitor_7::call_bank_monitor_install_tick_callback(c)?;
    Ok(())
}

fn a_ssx_audio_system_create(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_create)
}

fn e_ssx_audio_system_create(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_create(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `SSXAudioSystem_Destroy` (0x284c28): if the singleton exists, call the virtual method at
/// `*(**[singleton + 0x118] + 0x1d4) + 8/0xc` with `this = **[singleton+0x118] + delta`, `(3,
/// that object)`, then clear the singleton. An unwind before the call leaves the singleton alone.
pub fn ssx_audio_system_destroy(c: &mut Cpu) -> R<()> {
    let singleton = gp(c).wrapping_add(0x410);
    let sound = rd32(c, singleton);
    if sound != 0 {
        let object = sound_object(c, sound);
        let vtable = rd32(c, object.wrapping_add(0x1d4));
        let delta = c.lh(vtable.wrapping_add(8)) as u32;
        let func = rd32(c, vtable.wrapping_add(0xc));
        gcall(c, func, [object.wrapping_add(delta), 3, object])?;
    }
    c.sw(singleton, 0);
    Ok(())
}

fn a_ssx_audio_system_destroy(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_destroy)
}

fn e_ssx_audio_system_destroy(c: &mut Cpu, _: &Args) -> Done {
    ssx_audio_system_destroy(c)?;
    Ok(Out::VOID)
}

/// `SSXAudioSystem_SetOutputMode(SSXAudioSystem* sys, int mode)` (0x2854a8): call the sound
/// manager's stop-all with `*[ *[sys + 0x118] + 0x1d8 ]` and the mode; when its whole result is
/// 2 remember the mode at `sys + 0x62b0`. Returns the callee's whole `v0`.
pub fn ssx_audio_system_set_output_mode(c: &mut Cpu, sys: u32, mode: u32) -> R<u64> {
    let bank = sound_object(c, sys);
    // `cSndPlayOpts::_vb$9cSoundSys`, the first word of the bank manager's bank monitor.
    let target = vbase(c, bank.wrapping_add(0x1d8));
    let args = Args::whole(&[sx(target), sx(mode)]);
    let result = icall(c, SOUND_MANAGER_REF_STOPALL, &args)?.v0;
    if result == 2 {
        with_audio(c, sys, |a| a.audio_mode = mode as i32);
    }
    Ok(result)
}

fn a_ssx_audio_system_set_output_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sys, mode) = (arg(c, 0), arg(c, 1));
    let r = ssx_audio_system_set_output_mode(c, sys, mode);
    done_v0_64(c, ra, r);
}

/// `void SSXAudioSystem_SetMode(SSXAudioSystem* self, int mode)` (0x285be0): store the mode at
/// `+0x6474` only when it differs (whole-register compare, `sw` of the low word).
pub fn ssx_audio_system_set_mode(c: &mut Cpu, this: u32, mode: u64) {
    let cur = read_audio(c, this, |a| sx(a.audio_update_state as u32));
    if cur != mode {
        with_audio(c, this, |a| a.audio_update_state = mode as i32);
    }
}

fn a_ssx_audio_system_set_mode(c: &mut Cpu) {
    let (this, mode) = (arg(c, 0), arg64(c, 1));
    ssx_audio_system_set_mode(c, this, mode);
    ret(c);
}

// --- SSXAudioSystem_Compute3DPan. ---------------------------------------------------------------

const PAN_UP: FpuF32 = FpuF32(0x41c8_0000);
const PAN_BACK: FpuF32 = FpuF32(0xc2c8_0000);

const AZ_LEFT: i32 = -0x4654;
const AZ_RIGHT: i32 = -0x4650;
const AZ_PI_ADD: i32 = -0x464c;
const AZ_PI_SUB: i32 = -0x4648;
const AZ_TO_ANGLE: i32 = -0x4644;
const EL_DOWN: i32 = -0x4640;
const EL_UP: i32 = -0x463c;
const EL_PI_ADD: i32 = -0x4638;
const EL_PI_SUB: i32 = -0x4634;
const EL_TO_ANGLE: i32 = -0x4630;

/// `atan(y / x)` folded to a full angle: `x == 0` gives `y` (when `y == 0`), `+pi/2` or `-pi/2`;
/// otherwise `atan(y/x)` plus/minus pi when `x < 0`. The division is left in `f12` for the
/// `Math_Atan` call.
fn pan_angle(c: &mut Cpu, y: FpuF32, x: FpuF32, k: [i32; 4]) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        if y.eq_s(zero) {
            Ok(y)
        } else if zero.le(y) {
            Ok(gp_lit(c, k[1]))
        } else {
            Ok(gp_lit(c, k[0]))
        }
    } else {
        let quotient = y.div(x);
        c.f[12] = quotient.0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let atan = FpuF32(c.f[0]);
        if x.lt(zero) {
            if zero.lt(y) {
                Ok(atan + gp_lit(c, k[2]))
            } else {
                Ok(atan - gp_lit(c, k[3]))
            }
        } else {
            Ok(atan)
        }
    }
}

/// `angle * to_binary`, truncated to a signed 32-bit integer (`cvt.w.s` result).
fn binary_angle(c: &mut Cpu, angle: FpuF32, k: i32) -> i32 {
    let scaled = angle * gp_lit(c, k);
    scaled.to_i32()
}

/// The direction of a sound from its listener, as binary angles (0x10000 is a full turn).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pan3D {
    pub azimuth: u16,
    pub elevation: i16,
}

/// The answer of `SSXAudioSystem_Compute3DPan`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The squared distance to the listener; 1.0 when no game module is loaded.
    pub distance_squared: FpuF32,
    /// `None` when no game module is loaded: the game then leaves its caller's record alone.
    pub pan: Option<Pan3D>,
}

/// Where the pan goes.
enum PanOutput<'a> {
    Owned(&'a mut Option<Pan3D>),
    /// A guest record with the azimuth at `+8` and the elevation at `+0xa`.
    Guest(u32),
}

impl PanOutput<'_> {
    fn azimuth(&mut self, c: &mut Cpu, angle: u32) {
        match self {
            Self::Owned(pan) => pan.get_or_insert_default().azimuth = angle as u16,
            Self::Guest(out) => c.sh(out.wrapping_add(8), angle.into()),
        }
    }

    fn elevation(&mut self, c: &mut Cpu, angle: u32) {
        match self {
            Self::Owned(pan) => pan.get_or_insert_default().elevation = angle as i16,
            Self::Guest(out) => c.sh(out.wrapping_add(0xa), angle.into()),
        }
    }
}

/// `float SSXAudioSystem_Compute3DPan(SSXAudioSystem* this, Emitter* e, Pan3D* out)`
/// (0x285930): the emitter position relative to its player's listener and the squared distance.
pub fn ssx_audio_system_compute_3d_pan(
    c: &mut Cpu,
    this: u32,
    emitter: u32,
    out: u32,
) -> R<FpuF32> {
    place_emitter(c, this, emitter, &mut PanOutput::Guest(out))
}

/// [`ssx_audio_system_compute_3d_pan`] for typed callers: the pan comes back by value.
pub fn ssx_audio_system_compute_3d_pan_value(c: &mut Cpu, this: u32, emitter: u32) -> R<Placement> {
    let mut pan = None;
    let distance_squared = place_emitter(c, this, emitter, &mut PanOutput::Owned(&mut pan))?;
    Ok(Placement {
        distance_squared,
        pan,
    })
}

/// `cRider::mPosition`, the source a rider's sounds keep a pointer to.
const RIDER_POSITION: u32 = 0x110;

/// The emitter's source position (x, y, z bits) through its `position` pointer `pos`: a rider's
/// own position (`&rider.position`, the typed field when a typed rider lives there), else the
/// instance's own copy or the caller's position read through a window.
fn emitter_source(c: &mut Cpu, emitter: u32, pos: u32) -> [u32; 3] {
    let rider = pos.wrapping_sub(RIDER_POSITION);
    if pos & 15 == 0 && c.live_object::<Rider>(rider).is_some() {
        let p = read_rider(c, rider, |r| r.position);
        return [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
    }
    instance_source(c, emitter, pos)
}

fn place_emitter(c: &mut Cpu, this: u32, emitter: u32, out: &mut PanOutput<'_>) -> R<FpuF32> {
    let app = call_v0(c, SSX_AUDIO_SYSTEM_GET_APP, [this])? as u32;
    if rd32(c, app.wrapping_add(0x84)) == 0 {
        return Ok(FpuF32::ONE);
    }
    let module = call_v0(c, GET_GAME_MODULE, [this])? as u32;
    let player = c.read_object::<BankMonitorInstance, _>(emitter, |i| i.player);
    let views = c.read_object::<GameModule, _>(module, |g| g.view_man);
    let pos_ptr = c.read_object::<BankMonitorInstance, _>(emitter, |i| i.position);
    let [x, y, z] = emitter_source(c, emitter, pos_ptr).map(FpuF32);
    // `PlayerCamera[player]` of the view manager.
    let listener = view_camera(c, views, player);
    let m = c.read_object::<GameCamera, _>(listener, |g| g.view_matrix);
    let row = |i: usize| {
        [
            VuF32(m[i * 4]),
            VuF32(m[i * 4 + 1]),
            VuF32(m[i * 4 + 2]),
            VuF32(m[i * 4 + 3]),
        ]
    };
    let rows = [row(0), row(1), row(2), row(3)];
    let vec = [VuF32(x.0), VuF32(y.0), VuF32(z.0), VuF32::ONE];
    let mut p = [VuF32::ZERO; 4];
    for (i, lane) in p.iter_mut().enumerate() {
        let mut acc = rows[0][i] * vec[0];
        acc = VuF32::madd(acc, rows[1][i], vec[1]);
        acc = VuF32::madd(acc, rows[2][i], vec[2]);
        *lane = VuF32::madd(acc, rows[3][i], vec[3]);
    }
    let lx = FpuF32(p[0].0);
    let ly = FpuF32(p[1].0);
    let lz = FpuF32(p[2].0);
    let scale = gp_lit(c, -0x4658);
    let raised = ly + PAN_UP;
    let pulled = lz + PAN_BACK;
    let enabled = read_audio(c, this, |a| a.audio_mode) as u32;
    let rx = lx * scale;
    let ry = raised * scale;
    let rz = pulled * scale;
    if enabled == 0 {
        out.elevation(c, 0);
        out.azimuth(c, 0);
    } else {
        let fixed = c.read_object::<BankMonitorInstance, _>(emitter, |i| i.word_a0);
        let azimuth = if fixed != 0 {
            let right = c.read_object::<BankMonitorInstance, _>(emitter, |i| i.word_a4);
            if right != 0 { 0x4000u32 } else { 0xc000u32 }
        } else {
            let angle = pan_angle(c, rx, rz, [AZ_LEFT, AZ_RIGHT, AZ_PI_ADD, AZ_PI_SUB])?;
            binary_angle(c, angle, AZ_TO_ANGLE) as u32
        };
        out.azimuth(c, azimuth);
        let xx = rx * rx;
        let zz = rz * rz;
        let horiz = (xx + zz).sqrt();
        let angle = pan_angle(c, ry, horiz, [EL_DOWN, EL_UP, EL_PI_ADD, EL_PI_SUB])?;
        let elevation = binary_angle(c, angle, EL_TO_ANGLE) as u32;
        out.elevation(c, elevation);
    }
    let xx = rx * rx;
    let yy = ry * ry;
    let zz = rz * rz;
    Ok((xx + yy) + zz)
}

fn a_ssx_audio_system_compute_3d_pan(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, emitter, out) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = ssx_audio_system_compute_3d_pan(c, this, emitter, out);
    done_f0(c, ra, r);
}

// --- StopAllSounds / UnloadWorldBanks / LoadMemoryBank. ---------------------------------------

/// `void SSXAudioSystem_StopAllSounds(SSXAudioSystem* self)` (0x285f48): stop the crowd audio
/// sources, then the bank monitor at `(*[self + 0x118]) + 0x1d8`.
pub fn audio_stop_all_sounds(c: &mut Cpu, this: u32) -> R<()> {
    crate::soundsys_26::call_crowd_audio_stop_all(c, this)?;
    let monitor = sound_object(c, this);
    crate::bankmonitor::call_bank_monitor_stop_all(c, monitor.wrapping_add(0x1d8))?;
    Ok(())
}

fn a_audio_stop_all_sounds(c: &mut Cpu) {
    adapt(c, e_audio_stop_all_sounds)
}

fn e_audio_stop_all_sounds(c: &mut Cpu, a: &Args) -> Done {
    audio_stop_all_sounds(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_UnloadWorldBanks(self)` (0x286c00): unload the crowd, finish the current
/// load queue entry, unload banks 0..17 except 13, free the bank memory at 3 and 12, flush the
/// load queue and unload the grunt banks.
pub fn ssx_audio_system_unload_world_banks(c: &mut Cpu, this: u32) -> R<()> {
    crate::soundsys_7::call_crowd_audio_unload(c, this)?;
    let queue = sound_object(c, this);
    crate::ssxaudio_7::call_snd_load_queue_finish_current(c, queue, 1)?;
    // The chain is read again before every call, as the old body did.
    for i in (0..17u32).filter(|&i| i != 13) {
        let queue = sound_object(c, this);
        ssx3_game_fe::menu_audio_control_support::call_unload_bank_adapter(c, queue, i)?;
    }
    let queue = sound_object(c, this);
    crate::bankmanager::call_snd_bank_man_free_bank_memory(c, queue, 3)?;
    let queue = sound_object(c, this);
    crate::bankmanager::call_snd_bank_man_free_bank_memory(c, queue, 0xc)?;
    let queue = sound_object(c, this);
    crate::asyncsys_2::call_snd_load_queue_flush(c, queue)?;
    crate::soundsys_2::call_unload_grunt_banks(c, this)?;
    Ok(())
}

fn a_ssx_audio_system_unload_world_banks(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_unload_world_banks)
}

fn e_ssx_audio_system_unload_world_banks(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_unload_world_banks(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `SSXAudioSystem::LoadMemoryBank(self, id, data)` (0x286ca8): for a non-null bank image load
/// bank `id >> 8` + 8 from memory (passing the data pointer), then mark the loaded slot
/// (`+0x6c70 + 4*(id>>8)` = 1, `+0x6c78 + 4*(id>>8)` = `id & 0xff`).
pub fn ssx_audio_system_load_memory_bank(c: &mut Cpu, this: u32, id: u32, data: u64) -> R<()> {
    let bank = id >> 8;
    if data != 0 {
        let queue = sound_object(c, this);
        crate::bankmanager_3::call_snd_bank_man_load_bank_from_memory(
            c,
            queue,
            bank.wrapping_add(8),
            data as u32,
            0x20000,
        )?;
        if bank < 2 {
            with_audio(c, this, |a| {
                a.track_bank_loaded[bank as usize] = 1;
                a.track_bank_loaded_section[bank as usize] = (id & 0xff) as i32;
            });
        } else {
            // A bank past the two slots: the old body wrote on, into the bytes after them.
            let at = this.wrapping_add(bank << 2);
            c.sw(at.wrapping_add(0x6c70), 1);
            c.sw(at.wrapping_add(0x6c78), (id & 0xff) as u64);
        }
    }
    Ok(())
}

fn a_ssx_audio_system_load_memory_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, id, data) = (arg(c, 0), arg(c, 1), arg64(c, 2));
    let r = ssx_audio_system_load_memory_bank(c, this, id, data);
    done_void(c, ra, r);
}

// --- EnterGameInit / OnResetRace. --------------------------------------------------------------

/// `void SSXAudioSystem_EnterGameInit(SSXAudioSystem* a)` (0x286e20): set mode 6, reset the world
/// trigger played list, restart the board loops, store the game module's id at `+0x582c`, look
/// up the BE library, and say the "20BB" line when byte `0x535c11` is 1 or 2.
pub fn ssx_audio_system_enter_game_init(c: &mut Cpu, this: u32) -> R<()> {
    call_ssx_audio_system_set_mode(c, this, 6)?;
    let played = rd32(c, gp(c).wrapping_add(0x21e4));
    crate::worldtriggermanager::call_world_trigger_manager_reset_played_list(c, played)?;
    crate::soundsys::call_ssx_audio_system_restart_all_board_loops(c, this)?;
    let module = call_v0(c, GET_GAME_MODULE, [this])? as u32;
    let table = c.read_object::<GameModule, _>(module, |g| g.ai);
    let value = c.read_object::<Ai, _>(table, |a| a.tick);
    with_audio(c, this, |a| a.grunt_cycle = value as i32);
    let _instance = call_v0(c, BE_LIBRARY_GET_INSTANCE, NO_ARGS)? as u32;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let flag = c.lb(0x0053_5c11);
    if flag == 1 || flag == 2 {
        crate::soundsys_25::call_ssx_audio_system_pa_say_20bb(c, this)?;
    }
    Ok(())
}

fn a_ssx_audio_system_enter_game_init(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_enter_game_init)
}

fn e_ssx_audio_system_enter_game_init(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_enter_game_init(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_OnResetRace(self)` (0x287108): reset the race sounds, and when the race
/// manager's track-group/event-mode checks allow it, restart the race sounds or track one.
pub fn ssx_audio_system_on_reset_race(c: &mut Cpu, this: u32) -> R<()> {
    crate::ssxaudio_4::call_ssx_audio_system_reset_race_sounds(c, this)?;
    let mut proceed = call_v0(c, IS_TRACK_GROUP_2_EVENT, [this])? != 0;
    if !proceed {
        proceed = call_v0(c, IS_TRACK_GROUP_3_EVENT, [this])? != 0;
    }
    if proceed {
        let event_mode = call_v0(c, IS_EVENT_MODE_4, [this])?;
        if event_mode == 0 {
            let world = rd32(c, gp(c).wrapping_sub(0x848));
            let current = read_audio(c, this, |a| a.gate_drop_heat);
            let manager = rd32(c, world.wrapping_add(0xc0));
            let target = read_game_mode_man(c, manager, |m| m.next_heat);
            if current >= target {
                let playing = call_v0(c, IS_TRACKED_SOUND_PLAYING, [this, 0, 0])?;
                if playing == 0 {
                    call_v0(c, TRACK_SOUND, [this, 0, 0, 0xffff_ffff, 0, 0])?;
                }
            }
        }
    }
    Ok(())
}

fn a_ssx_audio_system_on_reset_race(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_reset_race)
}

fn e_ssx_audio_system_on_reset_race(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_reset_race(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Volumes and gains. -----------------------------------------------------------------------

/// `float SSXAudioSystem_LevelToVolume(SSXAudioSystem *self, int level)` (0x2873d8): level times
/// the `.lit4` scale at `gp - 0x462c`, clamped to `[0, 1]`.
pub fn ssx_audio_system_level_to_volume(c: &mut Cpu, level: u32) -> FpuF32 {
    let scaled = FpuF32::from_i32(level as i32) * gp_lit(c, -0x462c);
    if FpuF32::ZERO.le(scaled) {
        scaled.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    }
}

fn a_ssx_audio_system_level_to_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_level_to_volume)
}

fn e_ssx_audio_system_level_to_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(ssx_audio_system_level_to_volume(c, a.w(1))))
}

/// `void SSXAudioSystem_SetMusicVolume(SSXAudioSystem* self, int level)` (0x287410): apply the
/// converted volume to channels 1 and 8, and to channel 2 when the music exists and the mode is
/// not the alternative one.
pub fn ssx_audio_system_set_music_volume(c: &mut Cpu, this: u32, level: u32) -> R<()> {
    call_ssx_audio_system_level_to_volume(c, level)?;
    let volume = FpuF32(c.f[0]);
    ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 1, volume.0)?;
    ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 8, volume.0)?;
    let (dj_speech, radio_mode) = read_audio(c, this, |a| (a.dj_speech, a.radio_mode_id));
    if dj_speech != 0 && radio_mode != 2 {
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 2, volume.0)?;
    }
    Ok(())
}

fn a_ssx_audio_system_set_music_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_music_volume)
}

fn e_ssx_audio_system_set_music_volume(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_music_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_SetSfxVolume(SSXAudioSystem* self, int level)` (0x287488): apply the
/// converted volume to SFX channels 5, 3, 6, 7 and (when the extra bank exists) 9 and 10.
pub fn ssx_audio_system_set_sfx_volume(c: &mut Cpu, this: u32, level: u32) -> R<()> {
    call_ssx_audio_system_level_to_volume(c, level)?;
    let volume = FpuF32(c.f[0]);
    for channel in [5u32, 3, 6, 7] {
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, channel, volume.0)?;
    }
    if read_audio(c, this, |a| a.arcade_sfx) != 0 {
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 9, volume.0)?;
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 0xa, volume.0)?;
    }
    Ok(())
}

fn a_ssx_audio_system_set_sfx_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_sfx_volume)
}

fn e_ssx_audio_system_set_sfx_volume(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_sfx_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_SetSpeechVolume(SSXAudioSystem* self, int level)` (0x287520): apply the
/// converted volume to speech channel 4.
pub fn audio_set_speech_volume(c: &mut Cpu, this: u32, level: u32) -> R<()> {
    call_ssx_audio_system_level_to_volume(c, level)?;
    ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 4, c.f[0])?;
    Ok(())
}

fn a_audio_set_speech_volume(c: &mut Cpu) {
    adapt(c, e_audio_set_speech_volume)
}

fn e_audio_set_speech_volume(c: &mut Cpu, a: &Args) -> Done {
    audio_set_speech_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `void SSXAudioSystem_SetSfxSubChannelsEnabled(AudioSystem* self, int on)` (0x2875d0):
/// zero volume on channels 9 and 10 when `on` is zero; otherwise copy channel 5's volume to 9
/// and 10; remember `on` at `+0x62b4`.
pub fn ssx_audio_system_set_sfx_sub_channels_enabled(c: &mut Cpu, this: u32, on: u64) -> R<()> {
    if on == 0 {
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 9, 0)?;
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 0xa, 0)?;
    } else {
        crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, 5)?;
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 9, c.f[0])?;
        crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, 5)?;
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, 0xa, c.f[0])?;
    }
    with_audio(c, this, |a| a.arcade_sfx = on as i32);
    Ok(())
}

fn a_ssx_audio_system_set_sfx_sub_channels_enabled(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_sfx_sub_channels_enabled)
}

fn e_ssx_audio_system_set_sfx_sub_channels_enabled(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_sfx_sub_channels_enabled(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The shared body of the three volume-level getters: read channel `channel`'s volume, multiply
/// by 11.0 and truncate to an integer.
fn volume_level(c: &mut Cpu, this: u32, channel: u32) -> R<u32> {
    crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, channel)?;
    let product = FpuF32(c.f[0]) * FpuF32(0x4130_0000);
    Ok(product.to_i32() as u32)
}

fn a_get_music_volume_level(c: &mut Cpu) {
    adapt(c, e_get_music_volume_level)
}

fn e_get_music_volume_level(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(volume_level(c, a.w(0), 1)?))
}

fn a_get_sfx_volume_level(c: &mut Cpu) {
    adapt(c, e_get_sfx_volume_level)
}

fn e_get_sfx_volume_level(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(volume_level(c, a.w(0), 5)?))
}

fn a_get_speech_volume_level(c: &mut Cpu) {
    adapt(c, e_get_speech_volume_level)
}

fn e_get_speech_volume_level(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(volume_level(c, a.w(0), 4)?))
}

/// `float SSXAudioSystem_GetChannelGain(self, channel, sub)` (0x287930): channel 4 with a
/// signed-64 `sub < 10` reads the sub-channel gain at `+0x636c + 4*sub`; otherwise the channel
/// gain at `+0x62c8 + 16*channel`.
pub fn ssx_audio_system_get_channel_gain(c: &mut Cpu, this: u32, channel: u64, sub: u64) -> FpuF32 {
    if channel != 4 || (sub as i64) >= 10 {
        let index = channel as u32;
        if index < 11 {
            fpu(read_audio(c, this, |a| {
                a.sound_volume[index as usize].applied_volume
            }))
        } else {
            // Not a channel: the old body read on, into the bytes after the table.
            rdf(c, this.wrapping_add(index << 4).wrapping_add(0x62c8))
        }
    } else {
        let index = sub as u32;
        if index < 10 {
            fpu(read_audio(c, this, |a| a.character_volume[index as usize]))
        } else {
            rdf(c, this.wrapping_add(index << 2).wrapping_add(0x636c))
        }
    }
}

fn a_ssx_audio_system_get_channel_gain(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_channel_gain)
}

fn e_ssx_audio_system_get_channel_gain(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(ssx_audio_system_get_channel_gain(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )))
}

// --- SetFadeGain. -----------------------------------------------------------------------------

/// One mix channel of `SetFadeGain`: `sound_volume[i].cur_volume` times `value` goes to its
/// `ducked_volume`, that times `mix_level[i]` to its `applied_volume`, and `value` to
/// `duck_level[i]`.
fn fade_simple(a: &mut SsxAudio, i: usize, value: FpuF32) {
    let cur = fpu(a.sound_volume[i].cur_volume);
    let level = fpu(a.mix_level[i]);
    let p = cur * value;
    a.duck_level[i] = field_f32(value);
    let q = p * level;
    a.sound_volume[i].ducked_volume = field_f32(p);
    a.sound_volume[i].applied_volume = field_f32(q);
}

/// `void SSXAudioSystem_SetFadeGain(SaMix* self, int mask, float v, float time)` (0x287a10):
/// `time == 0` applies `v` to the channels selected by `mask` (bit 2 is the master and
/// recomputes the ten mix outputs); otherwise stores a fade rate from `(v - current) / time * dt`.
pub fn ssx_audio_system_set_fade_gain(
    c: &mut Cpu,
    this: u32,
    mask: u32,
    value: FpuF32,
    time: FpuF32,
) {
    let zero = FpuF32::ZERO;
    if !time.eq_s(zero) {
        let current = fpu(read_audio(c, this, |a| a.duck_cur_value));
        let step = gp_lit(c, -0x4620);
        let diff = value - current;
        let rate = diff.div(time) * step;
        let is_zero = rate.eq_s(zero);
        with_audio(c, this, |a| {
            a.cur_duck = mask;
            a.duck_final_value = field_f32(value);
            a.duck_step = field_f32(rate);
            if !is_zero {
                a.ducking = 1;
            }
        });
        return;
    }
    // The master's ten coefficients: `gp + 0x43c + 4 * i` scales `character_volume[i]`.
    let coeffs = if mask & 0x4 != 0 {
        Some(
            [
                0x43c, 0x440, 0x444, 0x448, 0x44c, 0x450, 0x454, 0x458, 0x45c, 0x460,
            ]
            .map(|o| gp_lit(c, o)),
        )
    } else {
        None
    };
    with_audio(c, this, |a| {
        if mask & 0x1 != 0 {
            fade_simple(a, 1, value);
        }
        if mask & 0x2 != 0 {
            fade_simple(a, 5, value);
        }
        if let Some(coeffs) = coeffs {
            let master = fpu(a.sound_volume[4].cur_volume);
            let level = fpu(a.mix_level[4]);
            let av = master * value;
            let f0 = av * level;
            for (out, k) in a.character_volume.iter_mut().zip(coeffs) {
                *out = field_f32(f0 * k);
            }
            a.duck_level[4] = field_f32(value);
            a.sound_volume[4].ducked_volume = field_f32(av);
            a.sound_volume[4].applied_volume = field_f32(f0);
        }
        if mask & 0x8 != 0 {
            fade_simple(a, 2, value);
        }
        if mask & 0x80 != 0 {
            fade_simple(a, 3, value);
        }
        if mask & 0x20 != 0 {
            fade_simple(a, 6, value);
        }
        if mask & 0x40 != 0 {
            fade_simple(a, 7, value);
        }
        if mask & 0x10 != 0 {
            fade_simple(a, 8, value);
        }
        if mask & 0x100 != 0 {
            fade_simple(a, 9, value);
        }
        if mask & 0x200 != 0 {
            fade_simple(a, 10, value);
        }
    });
}

fn a_ssx_audio_system_set_fade_gain(c: &mut Cpu) {
    let (this, mask) = (arg(c, 0), arg(c, 1));
    let (value, time) = (farg(c, 0), farg(c, 1));
    ssx_audio_system_set_fade_gain(c, this, mask, value, time);
    ret(c);
}

/// `float SSXAudioSystem_GetPresetGain(SSXAudioSystem* self, int i, int pct)` (0x288370): a
/// negative whole-64 `pct` reads the stored preset gain (custom table at `+0x6440` when
/// `+0x6410` is set, default table at `+0x63e4` otherwise); a non-negative one converts its low
/// 32 bits (as a signed integer) and scales by the `.lit4` constant at `gp - 0x4618`.
pub fn ssx_audio_system_get_preset_gain(c: &mut Cpu, this: u32, index: u32, pct: u64) -> FpuF32 {
    if (pct as i64) < 0 {
        let custom = read_audio(c, this, |a| a.mixing);
        if index < 11 {
            fpu(read_audio(c, this, |a| {
                if custom != 0 {
                    a.mix_final_value[index as usize]
                } else {
                    a.mix_level[index as usize]
                }
            }))
        } else {
            // Not a preset: the old body read on, into the bytes after the table.
            let at = this.wrapping_add(index.wrapping_shl(2));
            rdf(
                c,
                at.wrapping_add(if custom != 0 { 0x6440 } else { 0x63e4 }),
            )
        }
    } else {
        let factor = gp_lit(c, -0x4618);
        FpuF32::from_i32(pct as u32 as i32) * factor
    }
}

fn a_ssx_audio_system_get_preset_gain(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_preset_gain)
}

fn e_ssx_audio_system_get_preset_gain(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(ssx_audio_system_get_preset_gain(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_SetMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_mode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00285be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_mode)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let (this, mode) = (x0, ssx3_ee_rt::cpu::sx(x1));
        ssx_audio_system_set_mode(c, this, mode);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_EnterGameInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_enter_game_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00286e20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_enter_game_init)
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
        let r = ssx_audio_system_enter_game_init(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_UnloadWorldBanks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_unload_world_banks(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00286c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_unload_world_banks)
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
        let r = ssx_audio_system_unload_world_banks(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetChannelGain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_channel_gain(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_channel_gain)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_get_channel_gain(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        c.f[0] = v.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetPresetGain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_preset_gain(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288370;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_preset_gain)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_get_preset_gain(c, x0, x1, ssx3_ee_rt::cpu::sx(x2));
        c.f[0] = v.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetMusicVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_music_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287410;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_music_volume)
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
        let r = ssx_audio_system_set_music_volume(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetSfxVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_sfx_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_sfx_volume)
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
        let r = ssx_audio_system_set_sfx_volume(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetSpeechVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_set_speech_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_set_speech_volume)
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
        let r = audio_set_speech_volume(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetSfxSubChannelsEnabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_sfx_sub_channels_enabled(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002875d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_sfx_sub_channels_enabled)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = ssx_audio_system_set_sfx_sub_channels_enabled(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_LevelToVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_level_to_volume(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002873d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_level_to_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_level_to_volume(c, x1);
        c.f[0] = v.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetFadeGain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_fade_gain(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287a10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_fade_gain)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (this, mask) = (x0, x1);
        let (value, time) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        ssx_audio_system_set_fade_gain(c, this, mask, value, time);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_create(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00284bb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_create)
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
        let r = ssx_audio_system_create(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_4bb0,
        a_ssx_audio_system_create,
        "SSXAudioSystem_Create",
    ),
    (
        0x0028_4c28,
        a_ssx_audio_system_destroy,
        "SSXAudioSystem_Destroy",
    ),
    (
        0x0028_54a8,
        a_ssx_audio_system_set_output_mode,
        "SSXAudioSystem_SetOutputMode",
    ),
    (
        0x0028_5930,
        a_ssx_audio_system_compute_3d_pan,
        "SSXAudioSystem_Compute3DPan",
    ),
    (
        0x0028_5be0,
        a_ssx_audio_system_set_mode,
        "SSXAudioSystem_SetMode",
    ),
    (
        0x0028_5f48,
        a_audio_stop_all_sounds,
        "SSXAudioSystem_StopAllSounds",
    ),
    (
        0x0028_6c00,
        a_ssx_audio_system_unload_world_banks,
        "SSXAudioSystem_UnloadWorldBanks",
    ),
    (
        0x0028_6ca8,
        a_ssx_audio_system_load_memory_bank,
        "SSXAudioSystem_LoadMemoryBank",
    ),
    (
        0x0028_6e20,
        a_ssx_audio_system_enter_game_init,
        "SSXAudioSystem_EnterGameInit",
    ),
    (
        0x0028_7108,
        a_ssx_audio_system_on_reset_race,
        "SSXAudioSystem_OnResetRace",
    ),
    (
        0x0028_73d8,
        a_ssx_audio_system_level_to_volume,
        "SSXAudioSystem_LevelToVolume",
    ),
    (
        0x0028_7410,
        a_ssx_audio_system_set_music_volume,
        "SSXAudioSystem_SetMusicVolume",
    ),
    (
        0x0028_7488,
        a_ssx_audio_system_set_sfx_volume,
        "SSXAudioSystem_SetSfxVolume",
    ),
    (
        0x0028_7520,
        a_audio_set_speech_volume,
        "SSXAudioSystem_SetSpeechVolume",
    ),
    (
        0x0028_75d0,
        a_ssx_audio_system_set_sfx_sub_channels_enabled,
        "SSXAudioSystem_SetSfxSubChannelsEnabled",
    ),
    (
        0x0028_7670,
        a_get_music_volume_level,
        "SSXAudioSystem_GetMusicVolumeLevel",
    ),
    (
        0x0028_76a0,
        a_get_sfx_volume_level,
        "SSXAudioSystem_GetSfxVolumeLevel",
    ),
    (
        0x0028_76d0,
        a_get_speech_volume_level,
        "SSXAudioSystem_GetSpeechVolumeLevel",
    ),
    (
        0x0028_7930,
        a_ssx_audio_system_get_channel_gain,
        "SSXAudioSystem_GetChannelGain",
    ),
    (
        0x0028_7a10,
        a_ssx_audio_system_set_fade_gain,
        "SSXAudioSystem_SetFadeGain",
    ),
    (
        0x0028_8370,
        a_ssx_audio_system_get_preset_gain,
        "SSXAudioSystem_GetPresetGain",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2530;
    const MAGIC: u32 = 0x5e20_0044;
    const ANS: u32 = DATA + 0x10000;
    const GVANS: u32 = DATA + 0x10300;
    const GVC: u32 = DATA + 0x10340;
    const RESULT: u32 = DATA + 0x12000;
    const OUTCOME: u32 = DATA + 0x12040;
    const CTOR_JOURNAL: u32 = DATA + 0x12400;
    const TRACK_JOURNAL: u32 = DATA + 0x12500;
    const SELF: u32 = DATA + 0x20000;
    const OUT: u32 = DATA + 0x28000;
    const EMIT: u32 = DATA + 0x28100;
    const APP: u32 = DATA + 0x29000;
    const MODULE: u32 = DATA + 0x29100;
    const PLAYERS: u32 = DATA + 0x29200;
    const LISTENER: u32 = DATA + 0x29400;
    const POS: u32 = DATA + 0x29800;
    const ALLOC: u32 = DATA + 0x29900;
    const POBJ: u32 = DATA + 0x2a000;
    const QOBJ: u32 = DATA + 0x2b000;
    const VTABLE: u32 = DATA + 0x2c000;
    const WORLD: u32 = DATA + 0x2d000;
    const MODFP: u32 = DATA + 0x2e000;
    const GPOBJ: u32 = DATA + 0x2f000;
    const INST: u32 = DATA + 0x30000;
    const IFACE: u32 = DATA + 0x30100;
    /// A typed rider whose position an emitter points at (0xb40 bytes).
    const RIDER: u32 = DATA + 0x32000;

    const I_EA_MEMALLOC: u32 = 0;
    const I_CTOR: u32 = 1;
    const I_BANKMON_INSTALL: u32 = 2;
    const I_SOUNDMAN_STOPALL: u32 = 3;
    const I_SET_MODE: u32 = 4;
    const I_RESET_PLAYED: u32 = 5;
    const I_RESTART_BOARDS: u32 = 6;
    const I_GET_GAME_MODULE: u32 = 7;
    const I_GET_INSTANCE: u32 = 8;
    const I_GET_INTERFACE: u32 = 9;
    const I_PASSAY: u32 = 10;
    const I_RESET_RACE: u32 = 11;
    const I_GROUP2: u32 = 12;
    const I_GROUP3: u32 = 13;
    const I_EVENT_MODE4: u32 = 14;
    const I_PLAYING: u32 = 15;
    const I_TRACK_SOUND: u32 = 16;
    const I_LEVEL_TO_VOLUME: u32 = 17;
    const I_SET_CHANNEL: u32 = 18;
    const I_CROWD_STOP_ALL: u32 = 20;
    const I_BANKMON_STOPALL: u32 = 21;
    const I_CROWD_UNLOAD: u32 = 22;
    const I_FINISH_CURRENT: u32 = 23;
    const I_UNLOAD_BANK: u32 = 24;
    const I_FREE_BANK_MEMORY: u32 = 25;
    const I_FLUSH_QUEUE: u32 = 26;
    const I_UNLOAD_GRUNT: u32 = 27;
    const I_LOAD_BANK: u32 = 28;
    const I_GET_APP: u32 = 29;
    const I_MATH_ATAN: u32 = 30;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Whether this seed takes the typed path (about half the seeds, a hash of the seed).
    fn typed_seed(seed: u32) -> bool {
        seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
    }

    /// On [`typed_seed`]s: the virtual-base words the function reads are live typed words with
    /// wrong bytes behind them, after every raw write of the fixture.
    fn adopt_vbases_on(c: &mut Cpu, seed: u32, words: &[u32]) {
        if typed_seed(seed) {
            for &w in words {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, w);
            }
        }
    }

    fn gpw(c: &mut Cpu, off: i32, bits: u32) {
        c.bus.write32(GAME_GP.wrapping_add(off as u32), bits);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn set_ans(c: &mut Cpu, idx: u32, v0: u64, f0: u32) {
        c.bus.write64(ANS + 16 * idx, v0);
        c.bus.write32(ANS + 16 * idx + 8, f0);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        arm(c);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(GVC, 0);
        r
    }

    macro_rules! gated_v0_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let a = ANS + 16 * $idx;
                    c.g[V0][0] = c.bus.read64(a);
                    c.f[0] = c.bus.read32(a + 8);
                    c.pc = c.g[RA][0] as u32;
                }
            )*
            fn arm_generic(_c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name); )*
            }
        };
    }

    gated_v0_fakes! {
        fake_ea_memalloc s10 OVERRIDE_00317D70 f_00317d70__generated I_EA_MEMALLOC;
        fake_bankmon_install s08 OVERRIDE_002ADBF0 f_002adbf0__generated I_BANKMON_INSTALL;
        fake_soundman_stopall s08 OVERRIDE_002ADF80 f_002adf80__generated I_SOUNDMAN_STOPALL;
        fake_set_mode s07 OVERRIDE_00285BE0 f_00285be0__generated I_SET_MODE;
        fake_reset_played s08 OVERRIDE_002B6900 f_002b6900__generated I_RESET_PLAYED;
        fake_restart_boards s07 OVERRIDE_002929D8 f_002929d8__generated I_RESTART_BOARDS;
        fake_get_game_module s07 OVERRIDE_0028B1C8 f_0028b1c8__generated I_GET_GAME_MODULE;
        fake_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated I_GET_INSTANCE;
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated I_GET_INTERFACE;
        fake_passay s08 OVERRIDE_002A39E0 f_002a39e0__generated I_PASSAY;
        fake_reset_race s07 OVERRIDE_002871B0 f_002871b0__generated I_RESET_RACE;
        fake_group2 s08 OVERRIDE_002A4168 f_002a4168__generated I_GROUP2;
        fake_group3 s08 OVERRIDE_002A41D8 f_002a41d8__generated I_GROUP3;
        fake_event_mode4 s08 OVERRIDE_002A4040 f_002a4040__generated I_EVENT_MODE4;
        fake_playing s08 OVERRIDE_00295028 f_00295028__generated I_PLAYING;
        fake_level_to_volume s07 OVERRIDE_002873D8 f_002873d8__generated I_LEVEL_TO_VOLUME;
        fake_set_channel s07 OVERRIDE_00287700 f_00287700__generated I_SET_CHANNEL;
        fake_crowd_stop_all s08 OVERRIDE_002A7718 f_002a7718__generated I_CROWD_STOP_ALL;
        fake_bankmon_stopall s08 OVERRIDE_002AD3C0 f_002ad3c0__generated I_BANKMON_STOPALL;
        fake_crowd_unload s08 OVERRIDE_002A6F38 f_002a6f38__generated I_CROWD_UNLOAD;
        fake_finish_current s07 OVERRIDE_00289DF0 f_00289df0__generated I_FINISH_CURRENT;
        fake_unload_bank s07 OVERRIDE_0028BCE8 f_0028bce8__generated I_UNLOAD_BANK;
        fake_free_bank_memory s07 OVERRIDE_0028BDE0 f_0028bde0__generated I_FREE_BANK_MEMORY;
        fake_flush_queue s07 OVERRIDE_0028A230 f_0028a230__generated I_FLUSH_QUEUE;
        fake_unload_grunt s08 OVERRIDE_0029F5E0 f_0029f5e0__generated I_UNLOAD_GRUNT;
        fake_load_bank s07 OVERRIDE_0028BE60 f_0028be60__generated I_LOAD_BANK;
        fake_get_app s07 OVERRIDE_0028B1C0 f_0028b1c0__generated I_GET_APP;
        fake_math_atan s10 OVERRIDE_0031C228 f_0031c228__generated I_MATH_ATAN;
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for (i, reg) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
            c.bus.write64(CTOR_JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let a = ANS + 16 * I_CTOR;
        c.g[V0][0] = c.bus.read64(a);
        c.f[0] = c.bus.read32(a + 8);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_channel_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(GVC);
        c.bus.write32(GVC, n.wrapping_add(1));
        c.g[V0][0] = 0;
        c.f[0] = c.bus.read32(GVANS + 4 * (n % 4));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_track_sound(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            c.bus.write64(TRACK_JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let a = ANS + 16 * I_TRACK_SOUND;
        c.g[V0][0] = c.bus.read64(a);
        c.f[0] = c.bus.read32(a + 8);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(0x0028_4c68, fake_ctor);
        hook(0x0028_7920, fake_get_channel_volume);
        hook(0x0029_5628, fake_track_sound);
        arm_generic(c);
        c.bus.write32(GATE, MAGIC);
    }

    fn finish_void(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
    }

    fn finish_v0(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn finish_f0(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
        c.bus.write32(RESULT, c.f[0]);
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident, $finish:ident) => {
            fn $new(c: &mut Cpu) {
                let r = c.g[RA][0] as u32;
                $adapter(c);
                $finish(c, r);
            }
        };
    }

    pair!(new_create, a_ssx_audio_system_create, finish_void);
    pair!(new_destroy, a_ssx_audio_system_destroy, finish_void);
    pair!(
        new_set_output_mode,
        a_ssx_audio_system_set_output_mode,
        finish_v0
    );
    pair!(
        new_compute_3d_pan,
        a_ssx_audio_system_compute_3d_pan,
        finish_f0
    );
    pair!(new_set_mode, a_ssx_audio_system_set_mode, finish_void);
    pair!(new_stop_all_sounds, a_audio_stop_all_sounds, finish_void);
    pair!(
        new_unload_world_banks,
        a_ssx_audio_system_unload_world_banks,
        finish_void
    );
    pair!(
        new_load_memory_bank,
        a_ssx_audio_system_load_memory_bank,
        finish_void
    );
    pair!(
        new_enter_game_init,
        a_ssx_audio_system_enter_game_init,
        finish_void
    );
    pair!(
        new_on_reset_race,
        a_ssx_audio_system_on_reset_race,
        finish_void
    );
    pair!(
        new_level_to_volume,
        a_ssx_audio_system_level_to_volume,
        finish_f0
    );
    pair!(
        new_set_music_volume,
        a_ssx_audio_system_set_music_volume,
        finish_void
    );
    pair!(
        new_set_sfx_volume,
        a_ssx_audio_system_set_sfx_volume,
        finish_void
    );
    pair!(
        new_set_speech_volume,
        a_audio_set_speech_volume,
        finish_void
    );
    pair!(
        new_set_sub_channels,
        a_ssx_audio_system_set_sfx_sub_channels_enabled,
        finish_void
    );
    pair!(new_get_music_level, a_get_music_volume_level, finish_v0);
    pair!(new_get_sfx_level, a_get_sfx_volume_level, finish_v0);
    pair!(new_get_speech_level, a_get_speech_volume_level, finish_v0);
    pair!(
        new_get_channel_gain,
        a_ssx_audio_system_get_channel_gain,
        finish_f0
    );
    pair!(
        new_set_fade_gain,
        a_ssx_audio_system_set_fade_gain,
        finish_void
    );
    pair!(
        new_get_preset_gain,
        a_ssx_audio_system_get_preset_gain,
        finish_f0
    );

    // --- Create / Destroy / SetOutputMode / SetMode. ---------------------------------------

    #[test]
    fn ssx_audio_system_create_boundary() {
        // Branches: singleton existing (no allocate/construct) and absent (EA_MemAllocNamed,
        // constructor with t0 = incoming a0, store v0); the bank monitor chain is read after.
        fakes::boundary_mapped(
            new_create,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_4bb0);
                fill(c, &mut r, SELF, 0x400);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                let exists = seed % 2 == 0;
                put32(
                    c,
                    GAME_GP.wrapping_add(0x410),
                    if exists { SELF } else { 0 },
                );
                let alloc = ALLOC + 0x40 * (seed % 8);
                set_ans(c, I_EA_MEMALLOC, sx(alloc) as u64, 0);
                set_ans(c, I_CTOR, sx(SELF) as u64, 0);
                set_args(c, &[SELF.wrapping_add(0x10 * (seed % 4))]);
                // Not when the typed side adopts a new audio system over the holder.
                if exists {
                    adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ]);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_destroy_boundary() {
        // Branches: no singleton; singleton with a vtable delta (positive/negative) and a fake
        // target; the singleton is cleared only after the call returns.
        fakes::boundary_mapped(
            new_destroy,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_4c28);
                fill(c, &mut r, SELF, 0x400);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                fill(c, &mut r, VTABLE, 0x20);
                if seed % 3 == 0 {
                    put32(c, GAME_GP.wrapping_add(0x410), 0);
                } else {
                    put32(c, GAME_GP.wrapping_add(0x410), SELF);
                    put32(c, QOBJ + 0x1d4, VTABLE);
                    let delta = ((r.next_u32() % 400) as i32 - 200) * 4;
                    c.bus.write16(VTABLE + 8, delta as u16);
                    put32(c, VTABLE + 0xc, 0x0000_4000);
                }
                adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_output_mode_boundary() {
        // Branches: callee result equal to 2 (store mode), high-bit-only 2 (no store), 0 and
        // random results; the mode register is forwarded as a1 and stored at +0x62b0.
        fakes::boundary_mapped(
            new_set_output_mode,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_54a8);
                fill(c, &mut r, SELF, 0x1c00);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                fill(c, &mut r, QOBJ, 0x400);
                put32(c, QOBJ + 0x1d8, ALLOC + 4 * (seed % 16));
                let mode = if seed % 2 == 0 {
                    1 + (seed / 2) % 3
                } else {
                    r.next_u32()
                };
                let result: u64 = match seed % 4 {
                    0 => 2,
                    1 => (1u64 << 32) | 2,
                    2 => 0,
                    _ => r.next_u32() as u64,
                };
                set_ans(c, I_SOUNDMAN_STOPALL, result, 0);
                set_args(c, &[SELF, mode]);
                adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ, QOBJ + 0x1d8]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_mode_boundary() {
        // Branches: equal mode (no store), low-word change, whole-64 comparison variants.
        fakes::boundary_mapped(
            new_set_mode,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_5be0);
                fill(c, &mut r, SELF, 0x1c00);
                let field = if seed % 3 == 0 { 5 } else { r.next_u32() };
                put32(c, SELF + 0x6474, field);
                let cur = sx(field) as u64;
                let mode = match seed % 5 {
                    0 => cur,
                    1 => sx(field.wrapping_add(1)) as u64,
                    2 => (cur & 0xffff_ffff) ^ (1u64 << 40),
                    3 => r.next_u32() as u64,
                    _ => 0,
                };
                set_args(c, &[SELF]);
                c.g[A1][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Compute3DPan. ---------------------------------------------------------------------

    fn pan_lits(c: &mut Cpu) {
        gpw(c, -0x4658, 0x3e80_0000);
        gpw(c, -0x4654, 0xbfc0_0000);
        gpw(c, -0x4650, 0x3fe0_0000);
        gpw(c, -0x464c, 0x4010_0000);
        gpw(c, -0x4648, 0x3fa0_0000);
        gpw(c, -0x4644, 0x4580_0000);
        gpw(c, -0x4640, 0xbfa0_0000);
        gpw(c, -0x463c, 0x3fc0_0000);
        gpw(c, -0x4638, 0x4060_0000);
        gpw(c, -0x4634, 0x3f00_0000);
        gpw(c, -0x4630, 0x4600_0000);
    }

    #[test]
    fn ssx_audio_system_compute_3d_pan_boundary() {
        // Branches: app has no game module (returns 1.0); pan disabled (zeroes both shorts);
        // enabled with fixed side left/right; angular azimuth x==0 with y ==0, >0, <0 and x!=0
        // with x>0, x<0/y>0, x<0/y<0, x<0/y==0; elevation with horizontal ==0 and y ==0, >0, <0,
        // and horizontal !=0; random matrices/positions. The elevation x<0 pi branches are
        // unreachable because sqrt(rx^2 + rz^2) is never negative.
        fakes::boundary_mapped(new_compute_3d_pan, 96, &pan_fixture, fakes::kernel_map, &[]);
    }

    /// The cases of [`ssx_audio_system_compute_3d_pan_boundary`], by seed.
    fn pan_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0028_5930);
        pan_lits(c);
        fill(c, &mut r, OUT, 8);
        fill(c, &mut r, EMIT, 0x100);
        fill(c, &mut r, LISTENER, 0x100);
        fill(c, &mut r, POS, 4);
        let case = seed % 16;
        let (module_ok, enabled, fixed, right, explicit): (
            bool,
            bool,
            u32,
            u32,
            Option<(f32, f32, f32)>,
        ) = if seed < 64 {
            match case {
                0 => (false, (seed / 16) & 1 != 0, 0u32, 0u32, None),
                1 => (true, false, 0, 0, None),
                2 => (true, true, 1, 1, Some((10.0, 0.0, 0.0))),
                3 => (true, true, 1, 0, Some((-10.0, 0.0, 0.0))),
                4 => (true, true, 0, 0, Some((0.0, 50.0, 100.0))),
                5 => (true, true, 0, 0, Some((-10.0, 50.0, 100.0))),
                6 => (true, true, 0, 0, Some((10.0, -50.0, 100.0))),
                7 => (true, true, 0, 0, Some((0.0, -25.0, 100.0))),
                8 => (true, true, 0, 0, Some((10.0, -25.0, 200.0))),
                9 => (true, true, 0, 0, Some((-10.0, 0.0, 200.0))),
                10 => (true, true, 0, 0, Some((10.0, 0.0, 0.0))),
                11 => (true, true, 0, 0, Some((-10.0, -25.0, 0.0))),
                12 => (true, true, 0, 0, Some((0.0, 0.0, 0.0))),
                13 => (true, true, 0, 0, Some((0.0, 0.0, 200.0))),
                14 => (true, true, 0, 0, Some((0.0, -50.0, 100.0))),
                _ => (true, true, 0, 0, None),
            }
        } else {
            (
                true,
                r.next_u32() % 4 != 0,
                (r.next_u32() % 4 == 0) as u32,
                r.next_u32() & 1,
                None,
            )
        };
        put32(c, APP + 0x84, if module_ok { MODULE } else { 0 });
        put32(c, MODULE + 0x84, PLAYERS);
        for i in 0..4u32 {
            put32(c, PLAYERS + 4 * i + 4, LISTENER);
        }
        let player = r.next_u32() % 4;
        // On typed seeds the view manager is live, and on half of those the emitter follows a
        // live rider's own position (players 2 and 3 read past `cameras`, into the manager's
        // next fields).
        let typed = typed_seed(seed);
        let on_rider = typed && (seed / 2) % 2 == 0;
        let pos = if on_rider { RIDER + 0x110 } else { POS };
        put32(c, EMIT + 0x84, player);
        put32(c, EMIT + 0x68, pos);
        put32(c, EMIT + 0xa0, fixed);
        put32(c, EMIT + 0xa4, right);
        put32(c, SELF + 0x62b0, enabled as u32);
        set_ans(c, I_GET_APP, sx(APP) as u64, 0);
        set_ans(c, I_GET_GAME_MODULE, sx(MODULE) as u64, 0);
        let atan = if seed % 2 == 0 {
            0x3e99_999a
        } else {
            r.f32(3.0)
        };
        set_ans(c, I_MATH_ATAN, 0, atan);
        if let Some((px, py, pz)) = explicit {
            put_words(
                c,
                LISTENER + 0x40,
                &[
                    1.0f32.to_bits(),
                    0,
                    0,
                    0,
                    0,
                    1.0f32.to_bits(),
                    0,
                    0,
                    0,
                    0,
                    1.0f32.to_bits(),
                    0,
                    0,
                    0,
                    0,
                    1.0f32.to_bits(),
                ],
            );
            put_words(
                c,
                pos,
                &[px.to_bits(), py.to_bits(), pz.to_bits(), r.next_u32()],
            );
        } else {
            for k in 0..16u32 {
                put32(c, LISTENER + 0x40 + 4 * k, r.edge_f32());
            }
            for k in 0..3u32 {
                put32(c, pos + 4 * k, r.edge_f32());
            }
            put32(c, pos + 12, r.next_u32());
        }
        set_args(c, &[SELF, EMIT, OUT]);
        if typed {
            crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, PLAYERS);
        }
        if on_rider {
            crate::difftest::adopt_stale::<Rider>(c, RIDER);
        }
    }

    /// The value form against the pointer form, whose record starts out random: the same calls,
    /// distance and angles, and `None` exactly where the pointer form leaves the record alone.
    #[test]
    fn compute_3d_pan_value_matches_pointer() {
        fn owned(c: &mut Cpu) {
            let (this, emitter, out) = (arg(c, 0), arg(c, 1), arg(c, 2));
            let placement = ssx_audio_system_compute_3d_pan_value(c, this, emitter).unwrap();
            if let Some(pan) = placement.pan {
                c.bus.write16(out + 8, pan.azimuth);
                c.bus.write16(out + 0xa, pan.elevation as u16);
            }
            put32(c, RESULT, placement.distance_squared.0);
        }
        let fixture = |c: &mut Cpu, seed| {
            fakes::may_not_return();
            pan_fixture(c, seed)
        };
        fakes::boundary_mapped(owned, 96, &fixture, fakes::kernel_map, &[]);
    }

    // --- StopAllSounds / UnloadWorldBanks / LoadMemoryBank. --------------------------------

    #[test]
    fn audio_stop_all_sounds_boundary() {
        // No branches; both callee calls and the monitor chain at (*[self+0x118])+0x1d8.
        fakes::boundary_mapped(
            new_stop_all_sounds,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_5f48);
                fill(c, &mut r, SELF, 0x400);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                set_args(c, &[SELF]);
                adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_unload_world_banks_boundary() {
        // The fixed loop over 0..17 skipping 13: unloads, two bank frees (3 and 12), queue
        // flush and unload-grunt calls; the chain is reread for each call.
        fakes::boundary_mapped(
            new_unload_world_banks,
            16,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_6c00);
                fill(c, &mut r, SELF, 0x400);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                set_args(c, &[SELF]);
                adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_load_memory_bank_boundary() {
        // Branches: null data (no call or writes); non-null data including high-bit-only
        // non-zero; bank indexes 0..12 and low bytes; writes to +0x6c70/+0x6c78.
        fakes::boundary_mapped(
            new_load_memory_bank,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_6ca8);
                fill(c, &mut r, SELF, 0x1c00);
                put32(c, SELF + 0x118, POBJ);
                put32(c, POBJ, QOBJ);
                let bank = (seed % 13) as u32;
                let low = (seed.wrapping_mul(37) & 0xff) as u32;
                let id = (bank << 8) | low;
                let data: u64 = match seed % 4 {
                    0 => 0,
                    1 => sx(ALLOC as u32) as u64,
                    2 => 1u64 << 32,
                    _ => r.next_u32() as u64,
                };
                set_args(c, &[SELF, id, data as u32]);
                c.g[A2][0] = data;
                adopt_vbases_on(c, seed, &[SELF + 0x118, POBJ]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EnterGameInit / OnResetRace. ------------------------------------------------------

    #[test]
    fn ssx_audio_system_enter_game_init_boundary() {
        // Branches: byte 0x535c11 equal to 1 or 2 (say 20BB) and every other value (no call);
        // module id stored at +0x582c and the BE library lookups.
        fakes::boundary_mapped(
            new_enter_game_init,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_6e20);
                fill(c, &mut r, SELF, 0x1c00);
                put32(c, MODULE + 0xc, MODFP);
                put32(c, MODFP + 8, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x21e4), GPOBJ);
                let flag: u8 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xff,
                    5 => 0x80,
                    6 => 0x7f,
                    _ => seed as u8,
                };
                c.bus.write8(0x0053_5c11, flag);
                set_ans(c, I_GET_GAME_MODULE, sx(MODULE) as u64, 0);
                set_ans(c, I_GET_INSTANCE, sx(INST) as u64, 0);
                set_ans(c, I_GET_INTERFACE, sx(IFACE) as u64, 0);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_on_reset_race_boundary() {
        // Branches: group 2 yes / group 3 no -> early return; group 3 yes; event mode 4 set;
        // current >= target; tracked sound playing; track sound called (with a3=-1, t0=t1=0);
        // signed 32-bit boundary values (including negative words) in the compare.
        fakes::boundary_mapped(
            new_on_reset_race,
            96,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7108);
                fill(c, &mut r, SELF, 0x1c00);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + 0xc0, MODFP);
                put32(c, MODFP + 0x70, 0);
                let (self_val, target_val) = match (seed / 12) % 3 {
                    0 => (0xffff_ffffu32, 0u32),
                    1 => (0u32, 1u32),
                    _ => (7u32, 7u32),
                };
                let (self_val, target_val) = match seed % 12 {
                    0 | 4 | 8 => (self_val, target_val),
                    1 | 5 | 9 => (0x8000_0000u32, 0u32),
                    2 | 6 | 10 => (0x7fff_ffffu32, 0u32),
                    _ => (0xffff_ffffu32, 0x8000_0000u32),
                };
                put32(c, SELF + 0x5824, self_val);
                put32(c, MODFP + 0x70, target_val);
                crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, MODFP);
                let nz = |r: &mut Rng| -> u64 {
                    if r.next_u32() % 3 == 0 {
                        1u64 << 32
                    } else {
                        r.next_u32() as u64
                    }
                };
                let (g2, g3, mode4, playing) = match seed % 12 {
                    0 => (nz(&mut r), 0, nz(&mut r), 0),
                    1 => (nz(&mut r), 0, 0, nz(&mut r)),
                    2 => (nz(&mut r), 0, 0, 0),
                    3 => (nz(&mut r), 0, 0, 0),
                    4 => (0, 0, 0, 0),
                    5 => (0, nz(&mut r), 0, 0),
                    6 => (nz(&mut r), 0, 0, nz(&mut r)),
                    7 => (nz(&mut r), 0, nz(&mut r), 0),
                    8 => (0, nz(&mut r), 0, 0),
                    9 => (nz(&mut r), 0, 0, 0),
                    10 => (nz(&mut r), 0, 0, nz(&mut r)),
                    _ => (nz(&mut r), nz(&mut r), 0, 0),
                };
                set_ans(c, I_GROUP2, g2, 0);
                set_ans(c, I_GROUP3, g3, 0);
                set_ans(c, I_EVENT_MODE4, mode4, 0);
                set_ans(c, I_PLAYING, playing, 0);
                set_ans(c, I_TRACK_SOUND, r.next_u32() as u64, 0);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LevelToVolume / SetMusicVolume / SetSfxVolume / SetSpeechVolume. -----------------

    #[test]
    fn ssx_audio_system_level_to_volume_boundary() {
        // Branches: negative scaled level (zero), in-range scaled level, level above 1.0;
        // varied `.lit4` scale (including zero/negative) and signed-low32 level values.
        fakes::boundary_mapped(
            new_level_to_volume,
            64,
            &|c, seed| {
                let _ = base(c, seed, 0x0028_73d8);
                let scale = [
                    0x3dba_2e8c,
                    0x3f80_0000,
                    0x0000_0000,
                    0x0000_0001,
                    0xbf80_0000,
                ][(seed % 5) as usize];
                gpw(c, -0x462c, scale);
                let levels = [
                    0u32,
                    1,
                    5,
                    10,
                    11,
                    12,
                    100,
                    0xffff_ffff,
                    0xffff_ff9c,
                    0x7fff_ffff,
                    0x8000_0000,
                ];
                let level = levels[(seed as usize / 5) % levels.len()];
                c.g[A1][0] = ((seed as u64) << 32) | level as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_music_volume_boundary() {
        // Branches: no music at +0x62b8; music in alternative mode (+0x608c == 2); music in
        // another mode (channel 2 also set). The converted volume is forwarded in f12.
        fakes::boundary_mapped(
            new_set_music_volume,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7410);
                fill(c, &mut r, SELF, 0x1c00);
                let has_music = seed % 3 != 0;
                put32(c, SELF + 0x62b8, if has_music { 1 } else { 0 });
                let alt = seed % 2 == 0;
                put32(c, SELF + 0x608c, if alt { 2 } else { 0 });
                let vol = [
                    0u32,
                    0x3f00_0000,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x4000_0000,
                    0x7f7f_ffff,
                ][((seed / 2) % 6) as usize];
                set_ans(c, I_LEVEL_TO_VOLUME, 0, vol);
                set_ans(c, I_SET_CHANNEL, r.next_u32() as u64, r.edge_f32());
                let level = r.next_u32();
                set_args(c, &[SELF, level]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_sfx_volume_boundary() {
        // Branches: no extra bank (+0x62b4 == 0 -> channels 5,3,6,7); extra bank (also 9,10).
        // The converted volume is forwarded in f12 to every channel call.
        fakes::boundary_mapped(
            new_set_sfx_volume,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7488);
                fill(c, &mut r, SELF, 0x1c00);
                let extra = seed % 2 == 0;
                put32(c, SELF + 0x62b4, if extra { 1 } else { 0 });
                let vol = [
                    0u32,
                    0x3f00_0000,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x4000_0000,
                    0x7f7f_ffff,
                ][((seed / 2) % 6) as usize];
                set_ans(c, I_LEVEL_TO_VOLUME, 0, vol);
                set_ans(c, I_SET_CHANNEL, r.next_u32() as u64, r.edge_f32());
                let level = r.next_u32();
                set_args(c, &[SELF, level]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn audio_set_speech_volume_boundary() {
        // No branches: convert the level and apply it to speech channel 4, forwarding f12.
        fakes::boundary_mapped(
            new_set_speech_volume,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7520);
                fill(c, &mut r, SELF, 0x1c00);
                let vol = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    [0u32, 0x3f00_0000, 0x3f80_0000, 0xbf80_0000][((seed / 3) % 4) as usize]
                };
                set_ans(c, I_LEVEL_TO_VOLUME, 0, vol);
                set_ans(c, I_SET_CHANNEL, r.next_u32() as u64, r.edge_f32());
                let level = r.next_u32();
                set_args(c, &[SELF, level]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_sfx_sub_channels_enabled_boundary() {
        // Branches: whole-64 `on == 0` (zero volumes on 9 and 10) and nonzero (channel 5's
        // volume read twice and copied to 9 and 10, with alternating answers); low-word-zero
        // high-bit-nonzero `on` takes the nonzero branch but stores 0 at +0x62b4.
        fakes::boundary_mapped(
            new_set_sub_channels,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_75d0);
                fill(c, &mut r, SELF, 0x1c00);
                let on: u64 = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => ((seed as u64) << 32) | 1,
                    _ => 1u64 << 32,
                };
                let a = [0x3f00_0000, 0x3f80_0000, 0x4000_0000, 0xbf00_0000];
                for k in 0..4u32 {
                    put32(c, GVANS + 4 * k, a[((seed / 4 + k) % 4) as usize]);
                }
                set_ans(c, I_SET_CHANNEL, r.next_u32() as u64, r.edge_f32());
                set_args(c, &[SELF]);
                c.g[A1][0] = on;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_music_volume_level_boundary() {
        // No branches: channel 1 volume * 11.0 truncated by cvt.w.s; edge float bits.
        fakes::boundary_mapped(
            new_get_music_level,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7670);
                let vol = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    [0u32, 0x3f00_0000, 0x3f80_0000, 0xbf80_0000, 0x7f7f_ffff]
                        [((seed / 4) % 5) as usize]
                };
                put32(c, GVANS, vol);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_sfx_volume_level_boundary() {
        // No branches: channel 5 volume * 11.0 truncated; edge float bits.
        fakes::boundary_mapped(
            new_get_sfx_level,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_76a0);
                let vol = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    [0u32, 0x3f00_0000, 0x3f80_0000, 0xbf80_0000, 0x7f7f_ffff]
                        [((seed / 4) % 5) as usize]
                };
                put32(c, GVANS, vol);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_speech_volume_level_boundary() {
        // No branches: channel 4 volume * 11.0 truncated; edge float bits.
        fakes::boundary_mapped(
            new_get_speech_level,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_76d0);
                let vol = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    [0u32, 0x3f00_0000, 0x3f80_0000, 0xbf80_0000, 0x7f7f_ffff]
                        [((seed / 4) % 5) as usize]
                };
                put32(c, GVANS, vol);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_channel_gain_boundary() {
        // Branches: channel != 4 (whole-64, including high-bit-only variation), channel 4
        // with signed-64 sub < 10 (including -1 and i64::MIN) and sub >= 10 (including
        // nonnegative full-64 with negative low word).
        fakes::boundary_mapped(
            new_get_channel_gain,
            80,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7930);
                fill(c, &mut r, SELF, 0x1c00);
                let cases: [(u64, u64); 10] = [
                    (4, 0),
                    (4, 9),
                    (4, 10),
                    (4, 0xffff_ffff_ffff_ffff),
                    (4, 0x8000_0000_0000_0000),
                    ((1u64 << 32) | 4, 5),
                    (sx(0u32) as u64, 0),
                    (sx(1u32) as u64, 3),
                    (sx(5u32) as u64, 9),
                    (4, 0x0000_0000_ffff_ffff),
                ];
                let (a1, a2) = cases[(seed % cases.len() as u32) as usize];
                set_args(c, &[SELF]);
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                let _ = &mut r;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_fade_gain_boundary() {
        // Branches: time (f13) equal to zero including -0 and denormals (immediate path) with
        // every mask bit 0..9 selected singly/all/random, including the master block; and
        // nonzero time (fade path) with zero rate (v == current) and nonzero rate (active set).
        fakes::boundary_mapped(
            new_set_fade_gain,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7a10);
                fill(c, &mut r, SELF, 0x1c00);
                let step =
                    [0x3c88_8889, 0x3f80_0000, 0x3e80_0000, 0xbf00_0000][((seed / 4) % 4) as usize];
                gpw(c, -0x4620, step);
                let coeff_offsets = [
                    0x43c, 0x440, 0x444, 0x448, 0x44c, 0x450, 0x454, 0x458, 0x45c, 0x460,
                ];
                for (k, off) in coeff_offsets.iter().enumerate() {
                    gpw(c, *off, (1.0f32 + 0.25 * k as f32).to_bits());
                }
                let fade = seed % 4 == 0;
                let (value_bits, time_bits) = if fade {
                    let val = [0x3f00_0000, 0x3f80_0000, 0xbf80_0000, 0x4000_0000]
                        [((seed / 4) % 4) as usize];
                    let time = [0x3f80_0000, 0x3f00_0000, 0x4120_0000, 0xc000_0000]
                        [((seed / 8) % 4) as usize];
                    if (seed / 4) % 2 == 0 {
                        put32(c, SELF + 0x63d0, val);
                    } else {
                        let cur =
                            [0x3e80_0000, 0xbf00_0000, 0x4040_0000][((seed / 4) % 3) as usize];
                        put32(c, SELF + 0x63d0, cur);
                    }
                    (val, time)
                } else {
                    let val = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        [
                            0u32,
                            0x3f00_0000,
                            0x3f80_0000,
                            0xbf80_0000,
                            0x4000_0000,
                            0x42c8_0000,
                        ][((seed / 5) % 6) as usize]
                    };
                    let time =
                        [0u32, 0x8000_0000, 0x0000_0001, 0x8000_0001][((seed / 3) % 4) as usize];
                    (val, time)
                };
                let mask = if fade {
                    r.next_u32() & 0x3ff
                } else {
                    match seed % 4 {
                        1 => 1u32 << ((seed / 4) % 10),
                        2 => 0x3ff,
                        3 => {
                            if seed % 8 == 3 {
                                0
                            } else {
                                r.next_u32() & 0x3ff
                            }
                        }
                        _ => 0,
                    }
                };
                set_args(c, &[SELF, mask]);
                c.g[A1][0] = mask as u64 | ((r.next_u32() as u64) << 32);
                c.f[12] = value_bits;
                c.f[13] = time_bits;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_preset_gain_boundary() {
        // Branches: negative whole-64 pct with custom flag 0/1 (default/custom table), indices
        // 0..8; nonnegative whole-64 pct with low-word signed conversion (i32::MIN, 0, -1,
        // positive), with varied `.lit4` scale.
        fakes::boundary_mapped(
            new_get_preset_gain,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8370);
                fill(c, &mut r, SELF, 0x1c00);
                let factor = [0x3c23_d70a, 0x3f00_0000, 0xbf00_0000, 0][((seed / 6) % 4) as usize];
                gpw(c, -0x4618, factor);
                put32(c, SELF + 0x6410, if seed % 2 == 0 { 1 } else { 0 });
                let index = (seed / 4) % 9;
                let pct: u64 = match seed % 8 {
                    0 => 0,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => 0x8000_0000_0000_0000,
                    3 => 0x0000_0000_8000_0000,
                    4 => 0x0000_0001_0000_0000,
                    5 => 100,
                    6 => 0x0000_0000_ffff_ffff,
                    _ => r.next_u32() as u64,
                };
                set_args(c, &[SELF, index]);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | index as u64;
                c.g[A2][0] = pct;
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! SNDDRV's per-tick logic in plain Rust (`docs/investigation/phase3-sound.md`).
//!
//! One [`SndDriver::tick`] is one SNDDRV tick: one AutoDMA half of 512 output
//! frames at 48 kHz (every 3,145,728 EE cycles). It does what `threadmain`
//! does after the AutoDMA interrupt:
//! 1. take the tag buffer the EE last sent (`SNDIOP_copytagbuf`);
//! 2. apply the command block to the SPU voices and the IOP software voices
//!    (`SNDIOP_updatevoices`, `SNDIOP_updateiopvoices`), reading each voice's
//!    next address (NAX) for the status block;
//! 3. mix the EE PCM and the IOP voices into the idle AutoDMA half
//!    (`SNDIOP_mix`);
//! 4. build the status block the EE reads.
//!
//! Then it renders the half on the SPU2 model, which the real hardware does
//! while the next tick is pending. The half written in step 3 plays in the
//! *next* tick's period, as on hardware.
//!
//! With four output channels (the game's DTS mode) step 3 builds one plane
//! per speaker instead (`SNDIOP_ee36_iop24_spu48`), each with its SPU core's
//! dry voice sum, and the tick's block carries them as quad frames. The PS2
//! sends those planes on to its DTS encoder and the S/PDIF output; none of
//! that is rebuilt here. The planes take the SPU sums rendered in the same
//! tick, which pairs the SPU voices with the EE and IOP mix as the stereo
//! path does (the PS2 reads the sums back a tick late).
//!
//! SPU access goes through LIBSD-style helpers that map to the SPU2 register
//! file (`ssx3_iop::spu2::Spu2::write_reg16` / `read`).

use ssx3_audio::SpeakerLayout;
use ssx3_iop::spu2::{BATCH, Spu2};

use crate::iopmix::IopMixer;
use crate::output::{PLANE_FRAMES, PlaneMixer, Resampler};
use crate::proto::*;

/// `volramplut` (0x3abd8): sweep rate by half the volume distance.
const VOL_RAMP: [u8; 128] = [
    0, 55, 51, 49, 47, 46, 45, 44, 43, 43, 42, 42, 41, 40, 40, 40, 39, 39, 39, 39, 37, 37, 37, 37,
    37, 37, 37, 37, 36, 36, 36, 36, 35, 35, 35, 35, 35, 35, 35, 35, 34, 34, 34, 34, 34, 34, 34, 34,
    33, 33, 33, 33, 33, 33, 33, 33, 32, 32, 32, 32, 32, 32, 32, 32, 31, 31, 31, 31, 31, 31, 31, 31,
    31, 31, 31, 31, 31, 31, 31, 31, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 29, 28, 28, 28, 28, 28, 28, 28, 28,
    28, 28, 28, 28, 28, 28, 28, 28,
];

/// `sndiopsafeloop` (0x3ac58): four silent PS-ADPCM blocks with flags 7
/// (loop start, repeat, end), uploaded to [`SAFE_LOOP_ADDR`].
fn safe_loop() -> [u8; 0x40] {
    let mut b = [0u8; 0x40];
    for blk in 0..4 {
        b[blk * 16 + 1] = 7;
    }
    b
}

/// Output frames per tick (one AutoDMA half).
pub const TICK_FRAMES: usize = 512;
/// EE cycles per tick: 512 frames at 48 kHz on a 294.912 MHz EE.
pub const TICK_EE_CYCLES: u64 = 3_145_728;

// SPU2 register offsets (per core: + 0x400 for core 1).
const VOLL: u32 = 0x0;
const VOLR: u32 = 0x2;
const PITCH: u32 = 0x4;
const ADSR1: u32 = 0x6;
const ADSR2: u32 = 0x8;
const ENVX: u32 = 0xA;
const VOLXL: u32 = 0xC;
const SSA: u32 = 0x0;
const LSAX: u32 = 0x4;
const NAX: u32 = 0x8;
const KON: u32 = 0x1A0;
const KOFF: u32 = 0x1A4;
/// Master volumes: 0x760 + core * 0x28 + {MVOL 0, EVOL 4, AVOL 8, BVOL 0xC}.
const MASTER: u32 = 0x760;

/// `vfix`: an s8 volume as a fixed 15-bit SPU volume (127 → 0x3FFF).
fn vfix(b: i8) -> u16 {
    if b < 0 {
        (b as u8 as u16) << 7
    } else {
        b as u16 * 0x81
    }
}

/// SNDDRV's cache of what it last applied to an SPU voice (`0x3ae18`).
#[derive(Clone, Copy, Default)]
struct SpuCache {
    word: u32,
    pitch: u16,
    vol: [i8; 2],
}

/// Per IOP software voice (`0x3af98`).
#[derive(Clone, Copy, Default)]
struct IopCache {
    word: u32,
    pitch: u16,
    dry: [i8; 6],
    wet: i8,
}

/// How SNDDRV's planes reach a layout's speakers.
struct PlaneMap {
    /// The speaker each plane feeds, by plane, as an index into the
    /// layout's interleaved frame.
    speaker: &'static [usize],
    /// The SPU dry sum each plane adds, `(core, side)` with side 0 = L
    /// (`SNDIOPcoreoutaddr`, 0x3abc8: 0x2400, 0x3400, 0x3000, 0x2000); core 0
    /// carries the front pair, core 1 the rear pair. `None`: the IOP adds its
    /// zero buffer (0x44c70).
    core: &'static [Option<(usize, usize)>],
}

/// Four speakers (`virtualspkrcfg3d[3]`: 0 front right, 1 rear right, 2 rear
/// left, 3 front left) onto [`SpeakerLayout::Quad`]'s FL FR RL RR.
const QUAD_PLANES: PlaneMap = PlaneMap {
    speaker: &[1, 3, 2, 0],
    core: &[Some((0, 1)), Some((1, 1)), Some((1, 0)), Some((0, 0))],
};

/// Five speakers and the LFE (`virtualspkrcfg3d[4]`: 0 centre, 1 front right,
/// 2 rear right, 3 rear left, 4 front left; plane 5 the LFE) onto
/// [`SpeakerLayout::Surround51`]'s FL FR C LFE RL RR. The SPU reaches only the
/// corners: the library pans its centre into the front pair itself.
const FIVE_ONE_PLANES: PlaneMap = PlaneMap {
    speaker: &[2, 1, 5, 4, 0, 3],
    core: &[
        None,
        Some((0, 1)),
        Some((1, 1)),
        Some((1, 0)),
        Some((0, 0)),
        None,
    ],
};

/// The plane map of a layout with one plane per speaker.
fn plane_map(layout: SpeakerLayout) -> Option<&'static PlaneMap> {
    match layout {
        SpeakerLayout::Quad => Some(&QUAD_PLANES),
        SpeakerLayout::Surround51 => Some(&FIVE_ONE_PLANES),
        _ => None,
    }
}

/// The EE PCM samples of one tick under `p`: one plane per output channel
/// and aux (at least the stereo pair), `ee_frames` each.
fn pcm_samples(p: &InitParams) -> usize {
    (p.channels as usize + p.aux as usize).max(2) * p.ee_frames()
}

/// What one tick produces.
pub struct TickOutput {
    /// Status block for the EE (`StatusBlock::to_bytes` at the init block's
    /// `status_ee`), followed by SIF command 1 type 0.
    pub status: StatusBlock,
    /// The speakers of [`TickOutput::audio`].
    pub layout: SpeakerLayout,
    /// 512 interleaved frames at 48 kHz in `layout`.
    pub audio: Vec<i16>,
}

/// What the tick mixed from the EE and the IOP voices, played as it renders the SPU.
enum Pending {
    /// Nothing (no PCM in the tag buffer): the SPU voices alone.
    Silence,
    /// One AutoDMA half: stereo frames for the SPU's core input.
    Stereo(Vec<[i16; 2]>),
    /// The EE planes and the IOP buses, resampled once the SPU sums are
    /// rendered.
    Planes { pcm: Vec<i16>, buses: Vec<Vec<i32>> },
}

/// The output path an init block selects: stereo below four channels, else
/// one plane per speaker. Only the mixes at 36/24 kHz that SSX 3 sets up are
/// built: four channels (the game's DTS mode) and five with the LFE (5.1).
fn layout_for(p: &InitParams) -> SpeakerLayout {
    if p.channels < 4 {
        return SpeakerLayout::Stereo;
    }
    match (p.channels, p.aux, p.ee_rate, p.iop_rate) {
        (4, 0, 36000, 24000) => SpeakerLayout::Quad,
        (5, 1, 36000, 24000) => SpeakerLayout::Surround51,
        _ => panic!(
            "snd: {} output channels + {} aux at EE {} Hz / IOP {} Hz: only 4, or 5 and the LFE, at 36000/24000 are built",
            p.channels, p.aux, p.ee_rate, p.iop_rate
        ),
    }
}

pub struct SndDriver {
    pub spu: Spu2,
    pub cfg: Option<InitParams>,
    mix: IopMixer,
    out: Resampler,
    planes: PlaneMixer,
    layout: SpeakerLayout,
    spu_cache: [SpuCache; SPU_VOICES],
    /// Volume sweep still running (`0x3b338`): re-evaluated every tick.
    ramp: [[bool; 2]; SPU_VOICES],
    iop_cache: [IopCache; IOP_VOICES],
    iop_active: [bool; IOP_VOICES],
    status: StatusBlock,
    wet_bits: u64,
    dry_bits: u64,
    quality: u8,
    /// `updatevoices` count (`0x3b2f4`): BVOL opens at the third.
    updates: u32,
    seq: u32,
    /// The IOP mix buses, one per output plane (at least two).
    buses: Vec<Vec<i32>>,
    /// Mixed in the previous tick; plays during this one.
    pending: Pending,
}

impl Default for SndDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl SndDriver {
    pub fn new() -> Self {
        let mut spu = Spu2::new();
        spu.trace = false;
        Self {
            spu,
            cfg: None,
            mix: IopMixer::new(IOP_VOICES, 2),
            out: Resampler::new(),
            planes: PlaneMixer::new(),
            layout: SpeakerLayout::Stereo,
            spu_cache: [SpuCache::default(); SPU_VOICES],
            ramp: [[false; 2]; SPU_VOICES],
            iop_cache: [IopCache::default(); IOP_VOICES],
            iop_active: [false; IOP_VOICES],
            status: StatusBlock::default(),
            wet_bits: 0,
            dry_bits: 0xFFFF_FFFF_FFFF,
            quality: 0,
            updates: 0,
            seq: 0,
            buses: vec![vec![0; 512]; 2],
            pending: Pending::Silence,
        }
    }

    // ---- LIBSD-style SPU access (voice index 0..47; 24.. = core 1) ----

    fn voice_base(v: usize) -> u32 {
        (v / 24) as u32 * 0x400 + (v % 24) as u32 * 0x10
    }
    fn addr_base(v: usize) -> u32 {
        (v / 24) as u32 * 0x400 + 0x1C0 + (v % 24) as u32 * 12
    }
    fn set_param(&mut self, v: usize, reg: u32, value: u16) {
        self.spu
            .write_reg16(Self::voice_base(v) + reg, value as u32);
    }
    fn get_param(&mut self, v: usize, reg: u32) -> u16 {
        self.spu.read(Self::voice_base(v) + reg) as u16
    }
    /// `sceSdSetAddr` with a byte address.
    fn set_addr(&mut self, v: usize, reg: u32, byte_addr: u32) {
        let w = byte_addr >> 1;
        let base = Self::addr_base(v) + reg;
        self.spu.write_reg16(base, w >> 16);
        self.spu.write_reg16(base + 2, w & 0xFFFF);
    }
    /// `sceSdGetAddr` (byte address).
    fn get_addr(&mut self, v: usize, reg: u32) -> u32 {
        let base = Self::addr_base(v) + reg;
        let hi = self.spu.read(base) & 0xFFFF;
        let lo = self.spu.read(base + 2) & 0xFFFF;
        (hi << 17) | (lo << 1)
    }
    /// `sceSdSetSwitch` for a 48-voice mask: core 0 = bits 0..23, core 1 =
    /// bits 24..47 (`SNDIOP_keyon` / `keyoff`).
    fn set_switch(&mut self, reg: u32, mask: u64) {
        for core in 0..2u32 {
            let m = (mask >> (core * 24)) as u32 & 0xFF_FFFF;
            if m != 0 {
                self.spu.write_reg16(core * 0x400 + reg, m & 0xFFFF);
                self.spu.write_reg16(core * 0x400 + reg + 2, m >> 16);
            }
        }
    }
    fn set_master(&mut self, core: u32, reg: u32, lr: [u16; 2]) {
        self.spu
            .write_reg16(MASTER + core * 0x28 + reg, lr[0] as u32);
        self.spu
            .write_reg16(MASTER + core * 0x28 + reg + 2, lr[1] as u32);
    }

    /// RPC fno 0: `SNDIOP_init`. With four channels the PS2 also sets up its
    /// DTS output (S/PDIF mode, AutoDMA calibration, sound RAM below the safe
    /// loop cleared); none of that is needed for the planes.
    pub fn init(&mut self, p: InitParams) {
        self.cfg = Some(p);
        let layout = layout_for(&p);
        if layout != self.layout {
            // The resamplers' last samples belong to the old layout's planes
            // (plane 0 is front right in quad, the centre in 5.1): a new
            // layout starts from silence, as the first init does.
            self.layout = layout;
            self.pending = Pending::Silence;
            self.out = Resampler::new();
            self.planes = PlaneMixer::new();
        }
        let planes = (p.channels + p.aux) as usize;
        self.mix = IopMixer::new(p.iop_voices as usize, planes);
        self.buses = vec![vec![0; p.iop_frames().max(1)]; planes.max(2)];
        for core in 0..2 {
            self.set_master(core, 0x0, [0x3FFF, 0x3FFF]);
            self.set_master(core, 0x4, [0, 0]);
        }
        self.set_master(0, 0xC, [0, 0]);
        // MMIX core 0 / 1 (input dry only); VMIX: the model mixes every voice dry.
        self.spu.write_reg16(0x198, 0x0FC0);
        self.spu.write_reg16(0x400 + 0x198, 0x0FCC);
        self.spu.dma_write(SAFE_LOOP_ADDR, &safe_loop());
        for v in 0..SPU_VOICES {
            self.set_param(v, PITCH, 0);
            self.set_addr(v, SSA, SAFE_LOOP_ADDR);
            self.set_addr(v, LSAX, SAFE_LOOP_ADDR);
            self.set_param(v, ADSR1, 0x000F);
            self.set_param(v, ADSR2, 0x0005);
            self.set_param(v, VOLL, 0);
            self.set_param(v, VOLR, 0);
        }
        self.set_switch(KON, (1u64 << SPU_VOICES) - 1);
    }

    /// SIF user command 0 type 1: one piece of a bank to SPU RAM.
    pub fn upload(&mut self, cmd: &UploadCmd, iop_ram: &[u8]) {
        let src = (cmd.iop_src & 0x1F_FFFF) as usize;
        let end = (src + cmd.size as usize).min(iop_ram.len());
        self.spu.dma_write(cmd.spu_dst, &iop_ram[src..end]);
    }

    /// One SNDDRV tick. `tag` is the EE's last tag buffer (the receive area
    /// in IOP RAM: replayed when the EE has not sent a new one, as SNDDRV
    /// does); `iop_ram` holds the IOP-RAM sample banks.
    pub fn tick(&mut self, tag: &[u8], iop_ram: &[u8]) -> TickOutput {
        if let (Some(cfg), Ok(t)) = (self.cfg, parse_tags(tag)) {
            if let Some(cmd) = &t.command {
                self.update_voices(cmd, iop_ram);
            }
            // A block of another plane count was built for a setup the
            // driver has not been told of yet (the EE rebuilds its sound
            // system and sends the init after): the tick plays the SPU alone.
            if !t.pcm.is_empty() && t.pcm.len() == pcm_samples(&cfg) {
                self.mix_half(cfg, &t.pcm, iop_ram);
            }
        }
        self.status.seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        let status = self.status.clone();
        // What was mixed plays now, with the voices as this tick left them.
        let audio = match std::mem::replace(&mut self.pending, Pending::Silence) {
            Pending::Silence => match plane_map(self.layout) {
                Some(map) => speaker_frames(&self.spu_planes(map), map),
                None => self.play_half(&[[0, 0]; TICK_FRAMES]),
            },
            Pending::Stereo(half) => self.play_half(&half),
            Pending::Planes { pcm, mut buses } => self.play_planes(&pcm, &mut buses),
        };
        TickOutput {
            status,
            layout: self.layout,
            audio,
        }
    }

    /// One AutoDMA half through the SPU's core 0 input: stereo frames.
    fn play_half(&mut self, half: &[[i16; 2]]) -> Vec<i16> {
        let mut audio = Vec::with_capacity(TICK_FRAMES * 2);
        for chunk in half.chunks(BATCH) {
            self.spu.push_input(0, chunk);
            audio.extend_from_slice(&self.spu.render_next());
        }
        audio
    }

    /// The tick's SPU dry sums by plane ([`PlaneMap::core`]); the SPU's own
    /// DAC output is not used.
    fn spu_planes(&mut self, map: &PlaneMap) -> Vec<[i16; PLANE_FRAMES]> {
        let mut planes = vec![[0i16; PLANE_FRAMES]; map.core.len()];
        for b in 0..TICK_FRAMES / BATCH {
            let dry = self.spu.render_next_parts().dry;
            for (plane, sum) in planes.iter_mut().zip(map.core) {
                if let Some((core, side)) = *sum {
                    for (n, f) in dry[core].iter().enumerate() {
                        plane[b * BATCH + n] = f[side];
                    }
                }
            }
        }
        planes
    }

    /// The planes of the EE block and IOP buses with the tick's SPU sums, as
    /// frames of the layout.
    fn play_planes(&mut self, pcm: &[i16], buses: &mut [Vec<i32>]) -> Vec<i16> {
        let map = plane_map(self.layout).expect("planes are mixed for a plane layout");
        let spu = self.spu_planes(map);
        let mut planes = vec![[0i16; PLANE_FRAMES]; map.speaker.len()];
        self.planes.ee36_iop24_spu48(pcm, buses, &spu, &mut planes);
        speaker_frames(&planes, map)
    }

    /// `SNDIOP_spusetvol`: move a voice volume towards the command's target,
    /// fixed when close, otherwise with a linear sweep.
    fn spu_set_vol(&mut self, v: usize, side: usize, target: i8) {
        let volx = self.get_param(v, VOLXL + side as u32 * 2);
        let cur = (volx >> 8) as u8 as i8;
        self.spu_cache[v].vol[side] = cur;
        let d = (target as i32 - cur as i32).abs();
        let reg = if side == 0 { VOLL } else { VOLR };
        if d >> 1 < 2 {
            self.set_param(v, reg, vfix(target));
            self.spu_cache[v].vol[side] = target;
            self.ramp[v][side] = false;
        } else {
            let c16 = volx as i16 as i32;
            let t16 = ((target as u8 as i32) << 24) >> 16;
            let rate = VOL_RAMP[(d >> 1) as usize] as u16;
            let value = if c16 < t16 {
                if c16 < 0 {
                    if t16 >= 0 { 0xB01B } else { 0xB000 | rate }
                } else {
                    0x8000 | rate
                }
            } else if c16 < 1 {
                0x9000 | rate
            } else if t16 < 1 {
                0xA01B
            } else {
                0xA000 | rate
            };
            self.set_param(v, reg, value);
            self.ramp[v][side] = true;
        }
    }

    /// `SNDIOP_updatevoices` (0x37d1c).
    fn update_voices(&mut self, cmd: &CommandBlock, iop_ram: &[u8]) {
        self.updates += 1;
        if self.updates == 3 {
            self.set_master(0, 0xC, [0x7FFF, 0x7FFF]);
        }
        // SNDIOP_checkspueffect: reverb stays off in SSX 3 (mode 0); the SPU2
        // model has no effect unit, so EVOL/ESA are not modelled here.
        // Wet/dry bus bits: cached only (the model mixes every voice dry).
        self.dry_bits = cmd.dry_bits;
        self.wet_bits = cmd.wet_bits;
        let (mut kon, mut koff) = (0u64, 0u64);
        for v in 0..SPU_VOICES {
            let c = cmd.spu[v];
            let mut keyed = false;
            let mut started = 0;
            if c.pitch != self.spu_cache[v].pitch {
                self.set_param(v, PITCH, c.pitch);
                self.spu_cache[v].pitch = c.pitch;
            }
            if c.vol_l != self.spu_cache[v].vol[0] || self.ramp[v][0] {
                self.spu_set_vol(v, 0, c.vol_l);
            }
            if c.vol_r != self.spu_cache[v].vol[1] || self.ramp[v][1] {
                self.spu_set_vol(v, 1, c.vol_r);
            }
            if c.word != self.spu_cache[v].word {
                let a = c.word & 0x7F_FFFF;
                started = a;
                if a == 0 {
                    koff |= 1 << v;
                    self.spu_cache[v].word = c.word;
                } else if self.get_param(v, ENVX) == 0 {
                    self.set_addr(v, SSA, a);
                    self.set_addr(v, LSAX, SAFE_LOOP_ADDR);
                    self.set_param(v, ADSR1, 0x000F);
                    self.set_param(v, ADSR2, 0x0005);
                    self.set_param(v, VOLL, vfix(c.vol_l));
                    self.spu_cache[v].vol[0] = c.vol_l;
                    self.ramp[v][0] = false;
                    keyed = true;
                    self.set_param(v, VOLR, vfix(c.vol_r));
                    kon |= 1 << v;
                    self.spu_cache[v].vol[1] = c.vol_r;
                    self.ramp[v][1] = false;
                    self.spu_cache[v].word = c.word;
                } else {
                    // Still sounding: key off now, retry next tick.
                    koff |= 1 << v;
                    keyed = true;
                }
            }
            let nax = self.get_addr(v, NAX);
            let pos = if keyed {
                started
            } else if nax < SAFE_LOOP_END {
                0
            } else {
                nax
            };
            self.status.spu[v] = (c.word, pos);
        }
        self.update_iop_voices(cmd, iop_ram);
        if kon != 0 {
            self.set_switch(KON, kon);
        }
        if koff != 0 {
            self.set_switch(KOFF, koff);
        }
    }

    /// `SNDIOP_setiopvoicevol`: dry gains of an active IOP voice.
    fn set_iop_voice_vol(&mut self, i: usize, channels: usize) {
        if !self.iop_active[i] {
            return;
        }
        for ch in 0..channels {
            let g = self.iop_cache[i].dry[ch] as i32;
            let g = if g < 0 { g << 8 } else { g * 0x102 };
            self.mix.set_dry(i, ch, g);
        }
    }

    /// `SNDIOP_updateiopvoices` (0x373b8).
    fn update_iop_voices(&mut self, cmd: &CommandBlock, iop_ram: &[u8]) {
        let Some(cfg) = self.cfg else { return };
        if cmd.resample_quality != self.quality {
            self.quality = cmd.resample_quality;
            self.mix.set_quality(self.quality);
        }
        let channels = (cfg.channels + cfg.aux) as usize;
        for i in 0..(cfg.iop_voices as usize).min(IOP_VOICES) {
            let c = cmd.iop[i];
            self.status.iop[i].0 = c.word;
            if c.pitch != self.iop_cache[i].pitch {
                self.iop_cache[i].pitch = c.pitch;
                if self.iop_active[i] {
                    self.mix.set_pitch(i, (c.pitch as u32) << 4);
                }
            }
            let mut gains = false;
            for ch in 0..channels {
                if c.dry[ch] != self.iop_cache[i].dry[ch] {
                    self.iop_cache[i].dry[ch] = c.dry[ch];
                    gains = true;
                }
            }
            if gains {
                self.set_iop_voice_vol(i, channels);
            }
            if c.wet != self.iop_cache[i].wet {
                self.iop_cache[i].wet = c.wet;
                if self.iop_active[i] {
                    self.mix.set_wet(i, (c.wet as i32) << 8);
                }
            }
            if c.word != self.iop_cache[i].word {
                self.iop_cache[i].word = c.word;
                let hdr = c.word & 0x7F_FFFF;
                if hdr != 0 {
                    if self.iop_active[i] {
                        self.mix.stop(i);
                        self.iop_active[i] = false;
                    }
                    self.mix.play(i, hdr, iop_ram);
                    self.iop_active[i] = true;
                    self.status.iop[i].1 = 0;
                    self.mix.set_pitch(i, (self.iop_cache[i].pitch as u32) << 4);
                    self.set_iop_voice_vol(i, channels);
                    self.mix.set_wet(i, (self.iop_cache[i].wet as i32) << 8);
                } else if self.iop_active[i] {
                    self.mix.stop(i);
                    self.iop_active[i] = false;
                    self.status.iop[i].1 = -1;
                }
            }
            if self.iop_active[i] {
                self.status.iop[i].1 = self.mix.frame(i).max(0);
            }
        }
    }

    /// `SNDIOP_mix`: IOP voices and EE PCM into the next AutoDMA half, or
    /// with four channels kept for the planes.
    fn mix_half(&mut self, cfg: InitParams, pcm: &[i16], iop_ram: &[u8]) {
        let frames = cfg.iop_frames();
        self.mix.slice(iop_ram, &mut self.buses, frames);
        // Voices that ended inside the slice (`SNDIOP_mixvoicefree`).
        for i in 0..(cfg.iop_voices as usize).min(IOP_VOICES) {
            if self.iop_active[i] && !self.mix.is_active(i) {
                self.iop_active[i] = false;
                self.status.iop[i].1 = -1;
            }
        }
        if plane_map(self.layout).is_some() {
            let fresh = vec![vec![0; cfg.iop_frames().max(1)]; self.buses.len()];
            self.pending = Pending::Planes {
                pcm: pcm.to_vec(),
                buses: std::mem::replace(&mut self.buses, fresh),
            };
            return;
        }
        let mut half = [0i16; 1024];
        self.out.mix(
            cfg.ee_rate as u32,
            cfg.iop_rate as u32,
            pcm,
            &mut self.buses,
            &mut half,
        );
        // Half layout: [L 256][R 256][L 256][R 256] (0x800 bytes, 512 frames).
        let mut frames_out = Vec::with_capacity(TICK_FRAMES);
        for blk in 0..2 {
            let l = &half[blk * 512..blk * 512 + 256];
            let r = &half[blk * 512 + 256..blk * 512 + 512];
            for n in 0..256 {
                frames_out.push([l[n], r[n]]);
            }
        }
        self.pending = Pending::Stereo(frames_out);
    }
}

/// The planes as interleaved frames, each plane on its speaker
/// ([`PlaneMap::speaker`]).
fn speaker_frames(planes: &[[i16; PLANE_FRAMES]], map: &PlaneMap) -> Vec<i16> {
    let n = map.speaker.len();
    let mut out = vec![0i16; PLANE_FRAMES * n];
    for (plane, &speaker) in planes.iter().zip(map.speaker) {
        for (f, &v) in plane.iter().enumerate() {
            out[f * n + speaker] = v;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init(channels: u8) -> SndDriver {
        init_aux(channels, 0)
    }

    fn init_aux(channels: u8, aux: u8) -> SndDriver {
        let mut d = SndDriver::new();
        d.init(InitParams {
            version: 0x0008_0303,
            status_ee: 0,
            dts_ee: 0,
            ee_rate: 36000,
            iop_rate: 24000,
            channels,
            aux,
            iop_voices: 8,
            spu_fx_to_mixer: 0,
        });
        d
    }

    fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// A tag buffer: the command block (SPU voice records `(voice, word,
    /// vol_l, vol_r)`, pitch 0x1000), then `planes` planes of 384 EE samples.
    fn tags(seq: u32, voices: &[(usize, u32, i8, i8)], planes: &[i16]) -> Vec<u8> {
        let mut b = vec![0u8; 0x2c00];
        put(&mut b, 4, &seq.to_le_bytes());
        put(&mut b, 0x10, &3u32.to_le_bytes());
        put(&mut b, 0x14, &0x2a8u32.to_le_bytes());
        put(&mut b, 0x18 + 8, &0xffff_ffff_ffffu64.to_le_bytes());
        for &(v, word, l, r) in voices {
            let at = 0x18 + 0x20 + v * 8;
            put(&mut b, at, &word.to_le_bytes());
            put(&mut b, at + 4, &0x1000u16.to_le_bytes());
            put(&mut b, at + 6, &[l as u8, r as u8]);
        }
        let mut o = 0x2c0;
        put(&mut b, o, &1u32.to_le_bytes());
        put(
            &mut b,
            o + 4,
            &((planes.len() * 384 * 2) as u16).to_le_bytes(),
        );
        o += 0x10;
        for &v in planes {
            for _ in 0..384 {
                put(&mut b, o, &v.to_le_bytes());
                o += 2;
            }
        }
        put(&mut b, o, &5u32.to_le_bytes());
        put(&mut b, o + 4, &seq.to_le_bytes());
        put(&mut b, o + 0x10, &6u32.to_le_bytes());
        b
    }

    /// One channel of interleaved quad frames.
    fn speaker(audio: &[i16], k: usize) -> Vec<i16> {
        channel(audio, k, 4)
    }

    /// Channel `k` of interleaved `n`-channel frames.
    fn channel(audio: &[i16], k: usize, n: usize) -> Vec<i16> {
        audio.iter().skip(k).step_by(n).copied().collect()
    }

    #[test]
    fn stereo_ticks_stay_stereo() {
        let mut d = init(2);
        let out = d.tick(&tags(0, &[], &[0, 0]), &[]);
        assert_eq!(out.layout, SpeakerLayout::Stereo);
        assert_eq!(out.audio.len(), TICK_FRAMES * 2);
    }

    #[test]
    fn each_plane_plays_on_its_speaker() {
        let mut d = init(4);
        // Planes by speaker number: 0 front right, 1 rear right, 2 rear left,
        // 3 front left.
        let planes = [100, -200, 300, -400];
        let first = d.tick(&tags(0, &[], &planes), &[]);
        assert_eq!(first.layout, SpeakerLayout::Quad);
        assert_eq!(first.audio.len(), TICK_FRAMES * 4);
        // FL FR RL RR; frame 0 is the history (0), frame 1 three quarters.
        for (k, v) in [-400, 100, 300, -200].into_iter().enumerate() {
            let ch = speaker(&first.audio, k);
            assert_eq!(ch[..2], [0, (3 * v) >> 2], "speaker {k}");
            assert!(ch[2..].iter().all(|&x| x == v), "speaker {k}");
        }
        // The next tick starts from the history.
        let second = d.tick(&tags(1, &[], &planes), &[]);
        assert_eq!(&second.audio[..4], &[-400, 100, 300, -200]);
    }

    #[test]
    fn speaker_frames_put_planes_on_their_speakers() {
        let planes = |n: usize| -> Vec<[i16; PLANE_FRAMES]> {
            (0..n).map(|p| [p as i16 + 1; PLANE_FRAMES]).collect()
        };
        let quad = speaker_frames(&planes(4), &QUAD_PLANES);
        assert_eq!(&quad[..8], &[4, 1, 3, 2, 4, 1, 3, 2]);
        // FL FR C LFE RL RR from planes C FR RR RL FL LFE.
        let five_one = speaker_frames(&planes(6), &FIVE_ONE_PLANES);
        assert_eq!(&five_one[..12], &[5, 2, 1, 6, 4, 3, 5, 2, 1, 6, 4, 3]);
    }

    #[test]
    fn five_one_planes_play_on_their_speakers() {
        let mut d = init_aux(5, 1);
        // Planes C, FR, RR, RL, FL, LFE.
        let planes = [100, -200, 300, -400, 500, -600];
        let out = d.tick(&tags(0, &[], &planes), &[]);
        assert_eq!(out.layout, SpeakerLayout::Surround51);
        assert_eq!(out.audio.len(), TICK_FRAMES * 6);
        for (k, v) in [500, -200, 100, -600, -400, 300].into_iter().enumerate() {
            let ch = channel(&out.audio, k, 6);
            assert_eq!(ch[..2], [0, (3 * v) >> 2], "speaker {k}");
            assert!(ch[2..].iter().all(|&x| x == v), "speaker {k}");
        }
    }

    #[test]
    fn spu_cores_feed_the_front_and_rear_pairs() {
        // A looping PS-ADPCM block of constant samples at 0x6000.
        const AT: u32 = 0x6000;
        let mut block = [0x77u8; 16];
        block[0] = 0;
        block[1] = 7;
        let mut d = init(4);
        d.spu.dma_write(AT, &block);
        // Voice 0 (core 0) panned left, voice 24 (core 1) panned right.
        let voices = [
            (0, 0x0080_0000 | AT, 127, 0),
            (24, 0x0080_0000 | AT, 0, 127),
        ];
        let mut audio = Vec::new();
        for seq in 0..3 {
            audio = d.tick(&tags(seq, &voices, &[0; 4]), &[]).audio;
        }
        let [fl, fr, rl, rr] = [0, 1, 2, 3].map(|k| speaker(&audio, k));
        assert!(fl.iter().any(|&x| x != 0), "FL");
        assert!(rr.iter().any(|&x| x != 0), "RR");
        assert!(fr.iter().chain(&rl).all(|&x| x == 0), "FR and RL silent");
    }

    #[test]
    fn spu_cores_reach_the_corners_of_five_one() {
        const AT: u32 = 0x6000;
        let mut block = [0x77u8; 16];
        block[0] = 0;
        block[1] = 7;
        let mut d = init_aux(5, 1);
        d.spu.dma_write(AT, &block);
        // Core 0 left (FL), core 1 right (RR).
        let voices = [
            (0, 0x0080_0000 | AT, 127, 0),
            (24, 0x0080_0000 | AT, 0, 127),
        ];
        let mut audio = Vec::new();
        for seq in 0..3 {
            audio = d.tick(&tags(seq, &voices, &[0; 6]), &[]).audio;
        }
        let [fl, fr, c, lfe, rl, rr] = [0, 1, 2, 3, 4, 5].map(|k| channel(&audio, k, 6));
        assert!(fl.iter().any(|&x| x != 0), "FL");
        assert!(rr.iter().any(|&x| x != 0), "RR");
        let silent = fr.iter().chain(&c).chain(&lfe).chain(&rl);
        assert!(
            silent.into_iter().all(|&x| x == 0),
            "FR, C, LFE and RL silent"
        );
    }

    #[test]
    #[should_panic(expected = "only 4, or 5 and the LFE")]
    fn five_channels_without_the_lfe_halt() {
        init(5);
    }

    #[test]
    fn blocks_of_another_setup_play_as_silence() {
        // The EE rebuilds its sound system: its blocks change size before
        // the driver's init arrives, either way.
        let mut d = init(4);
        let out = d.tick(&tags(0, &[], &[100; 2]), &[]);
        assert_eq!(out.layout, SpeakerLayout::Quad);
        assert!(out.audio.iter().all(|&x| x == 0));
        let mut d = init(2);
        let out = d.tick(&tags(0, &[], &[100; 4]), &[]);
        assert_eq!(out.layout, SpeakerLayout::Stereo);
        assert!(out.audio.iter().all(|&x| x == 0));
        // The init brings the blocks back.
        d.init(InitParams {
            channels: 4,
            ..d.cfg.unwrap()
        });
        let out = d.tick(&tags(1, &[], &[100; 4]), &[]);
        assert_eq!(out.layout, SpeakerLayout::Quad);
        assert!(out.audio.iter().skip(8).all(|&x| x == 100));
    }

    #[test]
    fn a_new_layout_starts_without_the_old_planes() {
        let mut d = init_aux(5, 1);
        let out = d.tick(&tags(0, &[], &[1000; 6]), &[]);
        assert_eq!(out.layout, SpeakerLayout::Surround51);
        assert!(out.audio.iter().skip(12).all(|&x| x == 1000));
        let cfg = d.cfg.unwrap();
        for (channels, aux, layout) in [
            (4, 0, SpeakerLayout::Quad),
            (2, 0, SpeakerLayout::Stereo),
            (5, 1, SpeakerLayout::Surround51),
        ] {
            let planes = (channels + aux) as usize;
            d.init(InitParams {
                channels,
                aux,
                ..cfg
            });
            let out = d.tick(&tags(1, &[], &vec![1000; planes]), &[]);
            assert_eq!(out.layout, layout);
            // The first frame is the resamplers' initial state, not the old
            // layout's last samples; from the third on the block plays.
            let n = out.audio.len() / TICK_FRAMES;
            assert!(out.audio[..n].iter().all(|&x| x == 0), "{layout:?}");
            // Stereo plays through the SPU's master volume (0x3fff): 997.
            let steady = if layout == SpeakerLayout::Stereo {
                997
            } else {
                1000
            };
            assert!(
                out.audio[2 * n..].iter().all(|&x| x == steady),
                "{layout:?}"
            );
        }
    }
}

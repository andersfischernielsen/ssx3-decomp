//! Phase 3, sound: the native sound driver (`ssx3-snd`) in place of EA's IOP
//! driver (`docs/investigation/phase3-sound.md`).
//!
//! On by default (`SSX3_SND=iop` for the recompiled IOP driver). Then LIBSD.IRX / SNDDRV.IRX are not started
//! on the recompiled IOP (which keeps running the pad and memory-card
//! modules), so the game's `'SND'` RPC and SIF user command 0 reach the HLE
//! side (`sif.rs`), which hands them to [`NativeSnd`]:
//!
//! - RPC fno 0 (init) configures the driver; the first tick follows at once,
//!   as on the IOP (the init RPC itself wakes SNDDRV's main thread);
//! - user command 0 type 1 uploads bank data from IOP RAM to SPU RAM and
//!   answers with command 1 type 2 (token);
//! - every [`SOUND_TICK`] (512 frames at 48 kHz) [`service`] runs one
//!   tick on the tag buffer the EE last DMA'd to [`TAG_RX`], writes the
//!   status block to the EE and sends command 1 type 0 with `opt = TAG_RX`,
//!   which wakes the EE sound thread.

use std::sync::OnceLock;

use ssx3_ee_rt::Time;
use ssx3_snd::driver::{OUTPUT_RATE, SndDriver, TICK_FRAMES};
use ssx3_snd::proto::{InitParams, UploadCmd};

use crate::cpu::Cpu;

/// One sound driver tick: [`TICK_FRAMES`] output frames at the SPU2's 48 kHz. Machine time, so the
/// sound keeps the wall clock at every game rate.
pub const SOUND_TICK: Time = Time::from_samples(TICK_FRAMES as u64, OUTPUT_RATE as u64);

/// IOP RAM address the EE DMAs its tag buffer to (SNDDRV's receive area).
pub const TAG_RX: u32 = 0x0003_b3c4;
/// The EE's user command 1 handler (`SND_SifCmdHandler`).
pub const USER_CMD1_HANDLER: u32 = 0x003c_1578;
/// Largest tag buffer (`SND_InitIopCmdBuffer`).
const TAG_MAX: usize = 0x2c00;

pub struct NativeSnd {
    drv: SndDriver,
    /// The time of the next tick (`None` until the init RPC).
    next_tick: Option<Time>,
    sink: ssx3_audio::Sink,
    pub ticks: u64,
    /// When the last tick (scheduled or extra) ran (`run_tick` stamps
    /// it): the extra gate measures the gap from here, never from the
    /// schedule (which runs ahead while extras borrow from the future).
    last_tick: Time,
    /// The EE sent a tag buffer since the last tick (it answers each tick's
    /// command 1 with the next one: voice commands and the PCM it mixed).
    tag_fresh: bool,
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // Native by default; SSX3_SND=iop runs the recompiled IOP sound driver.
    *ON.get_or_init(|| ssx3_core::config::var("SSX3_SND").is_none_or(|v| v != "iop"))
}

fn state(c: &mut Cpu) -> &mut NativeSnd {
    m!(c).sif.native_snd.get_or_insert_with(|| {
        eprintln!("[snd] native sound driver (ssx3-snd) instead of SNDDRV on the IOP");
        Box::new(NativeSnd {
            drv: SndDriver::new(),
            next_tick: None,
            sink: ssx3_audio::Sink::from_env(),
            ticks: 0,
            last_tick: Time::ZERO,
            tag_fresh: false,
        })
    })
}

/// `'SND'` RPC call. `args` is the EE address of the send data.
pub fn rpc(c: &mut Cpu, fno: u32, args: u32, size: u32) {
    if fno != 0 {
        // 1 = shutdown, 2 = IOP effect preset (not used during play).
        return;
    }
    let data = c
        .bus
        .read_bytes(args & 0x01FF_FFFF, size.max(0x14) as usize);
    let Some(p) = InitParams::parse(&data) else {
        return;
    };
    // Once per sound system the game builds (at boot and on a speaker mode
    // change).
    eprintln!(
        "[snd] init: {} channels + {} aux, EE {} Hz / IOP {} Hz",
        p.channels, p.aux, p.ee_rate, p.iop_rate
    );
    if m!(c).sif.trace {
        eprintln!("[snd] init {p:?}");
    }
    let now = c.now();
    let s = state(c);
    s.drv.init(p);
    s.next_tick = Some(now);
    c.request_event();
    if m!(c).kernel.trace_threads {
        eprintln!("[thread] force cyc {}", c.now());
    }
}

/// SIF user command 0 (`packet` = the command packet bytes).
pub fn user_cmd0(c: &mut Cpu, packet: &[u8]) -> Option<u32> {
    let cmd = UploadCmd::parse(packet)?;
    let iop = std::mem::take(&mut m!(c).iop);
    state(c).drv.upload(&cmd, &iop);
    m!(c).iop = iop;
    Some(cmd.token)
}

/// Real-time mode: keep the device's queue at
/// [`crate::machine::audio_lead_frames`] (at least 60 ms), and look again
/// this often.
const RT_POLL: Time = Time::from_hz(4000);

/// Space real-time extra ticks half a sound period apart to limit bursts
/// while the sink is low. Measure from execution time: extras advance the
/// schedule ahead of the machine's time.
const MIN_EXTRA_GAP: Time = SOUND_TICK.divided(2);

/// Whether a real-time extra tick may run now: the sink is below lead, the EE
/// answered the last tick with a fresh tag buffer, and at least
/// [`MIN_EXTRA_GAP`] passed since a tick actually ran. Below half the lead
/// the gap gives way: the gap caps extras at two per period of machine time,
/// too few to feed the sink when the guest runs under half speed.
/// `queued` and `lead` are the ring's own ([`ring_share`]).
fn extra_due(now: Time, last_tick: Time, queued: Option<usize>, lead: usize, fresh: bool) -> bool {
    let Some(q) = queued else { return false };
    let spaced = now.saturating_sub(last_tick) >= MIN_EXTRA_GAP;
    fresh && q < lead && (spaced || q < lead / 2)
}

/// The queue and the lead without the `front` frames a pulling front end
/// holds downstream. Both count them (`Sink::queued_frames`, the engine's
/// lead), so with more downstream than the ring's lead the totals never fall
/// below half the lead, however empty the ring is.
fn ring_share(queued: Option<usize>, lead: usize, front: usize) -> (Option<usize>, usize) {
    (
        queued.map(|q| q.saturating_sub(front)),
        lead.saturating_sub(front),
    )
}

/// An EE → IOP DMA to `[dst, dst + size)` (`SifSetDma`): note a new tag
/// buffer.
pub fn note_dma(c: &mut Cpu, dst: u32, size: u32) {
    let o = dst & 0x1F_FFFF;
    if o <= TAG_RX
        && TAG_RX < o + size.max(1)
        && let Some(s) = m!(c).sif.native_snd.as_mut()
    {
        s.tag_fresh = true;
    }
}

/// Run the ticks that are due. Returns the time of the next one.
///
/// Ticks follow the machine's time (replays are exact). In real-time mode
/// ([`crate::machine::realtime`]) a guest slower than real time would starve
/// the device, so extra ticks run when its queue runs low, as the IOP runs
/// on its own clock on the console; they move the schedule along
/// so the total stays at real time. An extra tick waits for the EE's next
/// tag buffer: running one on the last buffer again would replay its PCM
/// (the music the EE mixes) and repeat its voice commands.
pub fn service(c: &mut Cpu) -> Option<Time> {
    if !enabled() {
        return None;
    }
    let s = m!(c).sif.native_snd.as_mut()?;
    let mut due = s.next_tick?;
    while c.now() >= due {
        run_tick(c);
        due += SOUND_TICK;
        m!(c).sif.native_snd.as_mut().unwrap().next_tick = Some(due);
    }
    if !crate::machine::realtime() {
        return Some(due);
    }
    let queued = |c: &mut Cpu| {
        m!(c)
            .sif
            .native_snd
            .as_ref()
            .and_then(|s| s.sink.queued_frames())
    };
    let fresh = |c: &mut Cpu| m!(c).sif.native_snd.as_ref().is_some_and(|s| s.tag_fresh);
    let lead = (crate::machine::audio_lead_frames() as usize).max(2880);
    // Extras borrow from the future: the next one waits at least
    // MIN_EXTRA_GAP after the tick that actually ran last.
    let last = m!(c).sif.native_snd.as_ref().unwrap().last_tick;
    let front = ssx3_audio::front_buffered_frames();
    let (ring, ring_lead) = ring_share(queued(c), lead, front);
    if extra_due(c.now(), last, ring, ring_lead, fresh(c)) {
        // One tick per fresh buffer, spaced at least MIN_EXTRA_GAP apart; the
        // EE answers within its own time and a later service call runs another.
        run_tick(c);
        due += SOUND_TICK;
        m!(c).sif.native_snd.as_mut().unwrap().next_tick = Some(due);
    }
    Some(due.min(c.now() + RT_POLL))
}

/// One sound driver tick: mix 512 frames from the tag buffer the EE last
/// sent, write the status back, signal the EE.
fn run_tick(c: &mut Cpu) {
    let now = c.now();
    let iop = std::mem::take(&mut m!(c).iop);
    let tag = &iop[TAG_RX as usize..TAG_RX as usize + TAG_MAX];
    let s = m!(c).sif.native_snd.as_mut().unwrap();
    let out = s.drv.tick(tag, &iop);
    s.sink.push_frames(out.layout, &out.audio);
    s.ticks += 1;
    s.last_tick = now;
    s.tag_fresh = false;
    let status_ee = s.drv.cfg.map_or(0, |p| p.status_ee);
    m!(c).iop = iop;
    if status_ee != 0 {
        c.bus
            .write_bytes(status_ee & 0x01FF_FFFF, &out.status.to_bytes());
    }
    reply(c, TAG_RX, 0);
}

/// The driver's user command 1 to the EE (`kind` 0 tick, 2 upload done): with a native handler
/// for it, the kernel runs that when interrupts are enabled (no packet, DMA or interrupt);
/// else the packet goes out as the IOP would send it.
pub fn reply(c: &mut Cpu, opt: u32, kind: u32) {
    if crate::kernel::native_handler(USER_CMD1_HANDLER).is_some() {
        m!(c).kernel.user_cmds.push_back((opt, kind));
        c.request_event();
    } else {
        crate::sif::send_user_cmd1(c, opt, kind);
    }
}

/// Flush the WAV capture.
pub fn shutdown(c: &mut Cpu) {
    if let Some(s) = m!(c).sif.native_snd.as_mut() {
        s.sink.flush();
    }
}

/// Status line part.
pub fn status(c: &Cpu) -> Option<String> {
    let s = mr!(c).sif.native_snd.as_ref()?;
    Some(format!(
        "snd native ticks {} audio {:.1}s",
        s.ticks,
        s.ticks as f64 * TICK_FRAMES as f64 / OUTPUT_RATE as f64
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAD: usize = 4096;
    /// Below lead but not below half of it: extras keep their spacing.
    const LOW: Option<usize> = Some(LEAD / 2);

    fn t(n: u64) -> Time {
        Time::from_cycles(n)
    }

    #[test]
    fn a_tick_is_512_frames_at_48_khz() {
        assert_eq!(SOUND_TICK.cycles(), 294_912_000 * 512 / 48_000);
        assert_eq!(SOUND_TICK.cycles(), 3_145_728);
        assert_eq!(MIN_EXTRA_GAP.cycles(), 3_145_728 / 2);
        assert_eq!(RT_POLL.cycles(), 294_912_000 / 4000);
    }

    #[test]
    fn extras_stay_spaced_while_the_sink_is_low() {
        // Each extra is stamped with its own cycle (`run_tick`), whatever
        // the schedule it pushed ahead says.
        let mut last = Time::ZERO;
        let mut fired = Vec::new();
        for now in (0..8 * SOUND_TICK.cycles()).step_by(100_000).map(t) {
            if extra_due(now, last, LOW, LEAD, true) {
                fired.push(now);
                last = now;
            }
        }
        assert!(!fired.is_empty());
        for w in fired.windows(2) {
            assert!(w[1] - w[0] >= MIN_EXTRA_GAP, "{w:?}");
        }
        // Half-tick spacing: about two extras per tick period, not eight.
        let per_tick = fired.len() as f64 / 8.0;
        assert!((1.5..=2.5).contains(&per_tick), "{per_tick}");
    }

    #[test]
    fn a_nearly_empty_sink_refills_without_the_gap() {
        // A guest under half speed gets too few extras from the gap alone.
        let low = Some(LEAD / 2 - 1);
        assert!(extra_due(t(1), t(0), low, LEAD, true));
        assert!(!extra_due(t(1), t(0), LOW, LEAD, true));
        assert!(!extra_due(t(1), t(0), low, LEAD, false));
    }

    #[test]
    fn a_tick_stamps_its_own_cycle_and_starts_the_gap() {
        // The real `service` and `run_tick`, which every tick goes through.
        // No device: the tick mixes into a sink that plays nothing.
        ssx3_audio::set_output(ssx3_audio::Output::Off);
        let mut c = crate::new_cpu();
        let due = SOUND_TICK * 3;
        let now = due + MIN_EXTRA_GAP / 2;
        c.cycles = now.cycles();
        {
            let s = state(&mut c);
            s.next_tick = Some(due);
            s.last_tick = Time::ZERO;
            s.tag_fresh = false;
        }
        let _ = service(&mut c);
        let s = mr!(&c).sif.native_snd.as_ref().unwrap();
        assert_eq!(s.ticks, 1);
        assert_eq!(s.next_tick, Some(due + SOUND_TICK));
        assert_eq!(s.last_tick, now);
        assert!(!extra_due(now + Time::CYCLE, s.last_tick, LOW, LEAD, true));
        assert!(!extra_due(
            now + MIN_EXTRA_GAP - Time::CYCLE,
            s.last_tick,
            LOW,
            LEAD,
            true
        ));
        assert!(extra_due(now + MIN_EXTRA_GAP, s.last_tick, LOW, LEAD, true));
    }

    #[test]
    fn a_large_downstream_buffer_does_not_hide_an_empty_ring() {
        // 84 ms held by the front end, 60 ms wanted in the ring, ring empty.
        let (front, total_lead) = (4032, 4032 + 2880);
        assert!(!extra_due(t(1), t(0), Some(front), total_lead, true));
        let (queued, lead) = ring_share(Some(front), total_lead, front);
        assert_eq!((queued, lead), (Some(0), 2880));
        assert!(extra_due(t(1), t(0), queued, lead, true));
    }

    #[test]
    fn stale_buffer_or_full_queue_never_fires() {
        assert!(!extra_due(Time::NEVER, t(0), Some(0), LEAD, false));
        assert!(!extra_due(Time::NEVER, t(0), Some(LEAD), LEAD, true));
        assert!(!extra_due(Time::NEVER, t(0), None, LEAD, true));
    }
}

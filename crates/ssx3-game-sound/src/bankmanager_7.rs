//! `bankmanager_7` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmanager-7`):
//! `SSXAudioSystem_RestartRaceMusic`, `SndBankMan_IsBankInUse` and `SndBankMan_GetBankHandle`.
//!
//! The audio system, its music player/monitor pointers, the game's 64-bit timer constants and
//! the bank manager's bank table stay in guest RAM at their addresses and layouts (other areas
//! and register-level callers still read them), through the named offsets below. Every callee
//! stays a call by address (`gcall` / `gcall_w`) so the call logs match the generated bodies.
//! The three `BankMonitor_KillTimersByCallback` calls and the final `BankMonitor_AddTimer` take
//! whole 64-bit timer words in `a1` and `a2`, so `gcall_w` builds all eight argument lanes
//! (`a0`..`a3`, `t0`..`t3`) with full 64-bit values: `AddTimer` also takes `3000` in `a1`,
//! `0` in `a3`, `4` in `t0` and the `GetCurrentSongSedValue` answer sign-extended in `t1`.
//! `SSXAudioSystem_RestartRaceMusic` reads the monitor chain `lw(lw(self + 0x118) + 0x1d8)`
//! before each kill call, and reads the monitor pointer for `AddTimer` before the
//! `GetCurrentSongSedValue` call (the old body caches it in `s0` across that call).
//!
//! `SndBankMan_IsBankInUse` keeps its `SND_Lock`/`SND_Unlock` bracket and the `SND_BankIsInUse`
//! check around the real bank-entry test; the bank offset is the saved index multiplied by
//! `0x60` (the old body keeps it in `s1` across the lock) and the handle comes from
//! `SndBankMan_GetBankHandle`, called by address to keep the call log. The `SND_Lock` test fake
//! leaves the argument registers alone, as the real lock body does not clobber `a1`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, scratch
//! registers the old bodies leave behind, and stale argument registers a callee has already
//! clobbered or ignores. Kernel services: none.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::soundsys_10::bm;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_SYSTEM_SET_MUSIC_STATE: u32 = 0x0028_def0;
const SSX_AUDIO_SYSTEM_PLAY_MUSIC: u32 = 0x0028_cf98;

const BANK_MONITOR_DESTROY_ALL: u32 = 0x002a_dde0;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;

const SND_LOCK: u32 = 0x003b_58a0;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`'s inline music player/monitor (`self + 0x118`); the monitor object is
/// `lw(lw(self + 0x118) + 0x1d8)`.
const AUDIO_PLAYER: u32 = 0x118;
/// `self + 0x530`: the music-system flag read by `RestartRaceMusic`.
#[cfg(test)]
const AUDIO_530: u32 = 0x530;
/// `self + 0x5828`: cleared/set to 1 before stopping the song in `RestartRaceMusic`.
#[cfg(test)]
const AUDIO_5828: u32 = 0x5828;

/// `SndBankMan`'s array of `SndBank` entries (`self + 0xacc`).
#[cfg(test)]
const MAN_BANKS: u32 = 0xacc;
/// One `SndBank` is `0x60` bytes; its state is word `+0` (1 = "in use") and its handle word `+4`.
const BANK_STRIDE: u32 = 0x60;
const BANK_STATE: u32 = 0x0;
const BANK_HANDLE: u32 = 0x4;

/// The 64-bit timer constants loaded (`ldl`/`ldr`) into `BankMonitor_*` arguments.
const TIMER_0: u32 = 0x004a_3648;
const TIMER_1: u32 = 0x004a_3650;
const TIMER_2: u32 = 0x004a_3658;

/// The music state stored by `RestartRaceMusic` (`0x12`).
const MUSIC_STATE_RACE: u32 = 0x12;
/// The Peak transition song tag that also restarts the music.
const SONG_TAG_PEAK_TRANSITION: u32 = 0x191;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`) and return `v0`
/// (low word; these callees return void or an ignored int).
fn gcall_w(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// The bank monitor object for `self`: `lw(lw(self + 0x118) + 0x1d8)`.
fn monitor_of(c: &mut Cpu, self_: u32) -> u32 {
    let player = rd(c, self_.wrapping_add(AUDIO_PLAYER));
    rd(c, player).wrapping_add(0x1d8)
}

// --- SSXAudioSystem. ---------------------------------------------------------------------------

/// `void SSXAudioSystem_RestartRaceMusic(cSSXAudio* self)` (0x28fae0): when game music is
/// enabled, kill the three timers of the race music's monitor, then unless a song is playing
/// (tag not 1..3 and not 0x191) and `self + 0x530` is set, store music state `0x12`, stop the
/// song, select and play a random song and arm the race music timer.
pub fn ssx_audio_restart_race_music(c: &mut Cpu, self_: u32) -> R<()> {
    let enabled = crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, self_)?;
    if enabled == 0 {
        return Ok(());
    }
    let player = self_.wrapping_add(AUDIO_PLAYER);
    // Each kill call re-reads the monitor chain; the timer word is loaded after the player
    // pointer and before the object pointer, as in the old body.
    for timer_addr in [TIMER_0, TIMER_1, TIMER_2] {
        let obj_ptr = rd(c, self_.wrapping_add(AUDIO_PLAYER));
        let timer = c.ld(timer_addr);
        let monitor = rd(c, obj_ptr).wrapping_add(0x1d8);
        gcall_w(
            c,
            BANK_MONITOR_DESTROY_ALL,
            [sx(monitor), timer, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, player)?;
    let in_transition = tag.wrapping_sub(1) < 3;
    if !in_transition
        && tag != SONG_TAG_PEAK_TRANSITION
        && read_audio(c, self_, |a| a.music_song_playing) != 0
    {
        return Ok(());
    }
    gcall(
        c,
        SSX_AUDIO_SYSTEM_SET_MUSIC_STATE,
        [self_, MUSIC_STATE_RACE],
    )?;
    with_audio(c, self_, |a| a.stop_speech_on_resume = 1);
    ssx3_game_fe::menu_audio_control_support::call_stop_song_adapter(c, player)?;
    crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, self_)?;
    gcall_w(
        c,
        SSX_AUDIO_SYSTEM_PLAY_MUSIC,
        [sx(self_), 0, 0, u64::MAX, 0, 0, 0, 0],
    )?;
    // The old body reads the monitor chain before the GetCurrentSongSedValue call and caches it
    // in s0 across that call; keep the read at that point.
    let monitor = monitor_of(c, self_);
    let sed = crate::bankmonitor_3::call_music_player_get_selected_song_sed_value(c, player)?;
    let timer = c.ld(TIMER_1);
    gcall_w(
        c,
        BANK_MONITOR_ADD_TIMER,
        [sx(monitor), 0xbb8, timer, 0, 4, sx(sed), 0, 0],
    )?;
    Ok(())
}

// --- SndBankMan. -------------------------------------------------------------------------------

/// `bool SndBankMan_IsBankInUse(SndBankMan* self, int idx)` (0x2b9f08): bracket the check with
/// `SND_Lock`/`SND_Unlock`; when bank entry `idx` has state 1, ask its handle through
/// `SndBankMan_GetBankHandle` and return whether `SND_BankIsInUse(handle)` is 1.
pub fn snd_bank_man_is_bank_in_use(c: &mut Cpu, self_: u32, idx: u32) -> R<u32> {
    gcall(c, SND_LOCK, [self_, idx])?;
    let table = bm(c, self_, |a| a.bank_manager_bank);
    let entry = table.wrapping_add(idx.wrapping_mul(BANK_STRIDE));
    let mut in_use = 0u32;
    if rd(c, entry.wrapping_add(BANK_STATE)) == 1 {
        let handle = call_snd_bank_man_get_bank_handle(c, self_, idx)?;
        let result = ssx3_game_sys::snd_util::call_bank_is_in_use(c, handle)?;
        in_use = if result == 1 { 1 } else { 0 };
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(in_use)
}

/// `int SndBankMan_GetBankHandle(SndBankMan* self, int idx)` (0x2b9f88): the handle word `+4` of
/// bank entry `idx` when its state is 1, else -1.
pub fn snd_bank_man_get_bank_handle(c: &mut Cpu, self_: u32, idx: u32) -> u32 {
    let table = bm(c, self_, |a| a.bank_manager_bank);
    let entry = table.wrapping_add(idx.wrapping_mul(BANK_STRIDE));
    if rd(c, entry.wrapping_add(BANK_STATE)) == 1 {
        rd(c, entry.wrapping_add(BANK_HANDLE))
    } else {
        0xffff_ffff
    }
}

// --- Register adapters (the override table). ---------------------------------------------------

fn a_ssx_audio_restart_race_music(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_ = abi::arg(c, 0);
    if ssx_audio_restart_race_music(c, self_).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_is_bank_in_use(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, idx) = (abi::arg(c, 0), abi::arg(c, 1));
    if let Ok(v) = snd_bank_man_is_bank_in_use(c, self_, idx) {
        c.g[RA][0] = ra;
        abi::set_ret(c, v);
        abi::ret(c);
    }
}

fn a_snd_bank_man_get_bank_handle(c: &mut Cpu) {
    let (self_, idx) = (abi::arg(c, 0), abi::arg(c, 1));
    let v = snd_bank_man_get_bank_handle(c, self_, idx);
    abi::set_ret(c, v);
    abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// SndBankMan_GetBankHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_get_bank_handle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b9f88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_get_bank_handle)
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
        let (self_, idx) = (x0, x1);
        let v = snd_bank_man_get_bank_handle(c, self_, idx);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_fae0,
        a_ssx_audio_restart_race_music,
        "SSXAudioSystem_RestartRaceMusic",
    ),
    (
        0x002b_9f08,
        a_snd_bank_man_is_bank_in_use,
        "SndBankMan_IsBankInUse",
    ),
    (
        0x002b_9f88,
        a_snd_bank_man_get_bank_handle,
        "SndBankMan_GetBankHandle",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary`
// (or `boundary_mapped` with `kernel_map` for the leaf with no guest calls).
// The fakes are hooked into their override slots and read fixed answers from
// the fixture area; `AddTimer` journals its `t0`..`t3` lanes into RAM.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};

    /// The gate word of the fakes (the real bodies run while it is off).
    const GATE: u32 = DATA + 0x2180;
    const MAGIC: u32 = 0x5e20_0009;

    /// Fixture regions, inside `DATA+0x10000..DATA+0x40000`.
    const FIX: u32 = DATA + 0x1_0000;
    const SELF: u32 = FIX;
    const TABLE: u32 = FIX + 0x2000;
    const PLAYER_OBJ: u32 = FIX + 0x6000;
    const MON_BASE: u32 = FIX + 0x6800;
    const ANS: u32 = DATA + 0x2_0000;
    const NANS: u32 = 16;
    const RESULT: u32 = DATA + 0x2_2000;
    const JOURNAL: u32 = DATA + 0x2_3000;

    const ID_IS_MUSIC_ENABLED: u32 = 0;
    const ID_DESTROY: u32 = 1;
    const ID_GET_TAG: u32 = 2;
    const ID_SET_MUSIC: u32 = 3;
    const ID_STOP_SONG: u32 = 4;
    const ID_SELECT: u32 = 5;
    const ID_PLAY: u32 = 6;
    const ID_GET_SED: u32 = 7;
    const ID_ADD_TIMER: u32 = 8;
    const ID_SND_LOCK: u32 = 9;
    const ID_GET_HANDLE: u32 = 10;
    const ID_BANK_IN_USE: u32 = 11;
    const ID_SND_UNLOCK: u32 = 12;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_args(c: &mut Cpu, args: &[u32]) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        for (i, &v) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(v);
        }
    }

    /// Answer the call (`V0` sign-extended) and clobber the caller-saved registers, as the
    /// real callees are free to do.
    fn reply(c: &mut Cpu, v: u32) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Journal the `t0`..`t3` lanes of the `n`th call (the oracle's call log compares only
    /// `a0`..`a3` and `f12`/`f13`).
    fn record_t(c: &mut Cpu) {
        let n = c.bus.read32(JOURNAL);
        c.bus.write32(JOURNAL, n.wrapping_add(1));
        let base = JOURNAL + 0x10 + (n & 15) * 0x20;
        for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
            let v = c.g[r][0];
            c.bus.write64(base + 8 * i as u32, v);
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        fall_back($c, prev_cell($name));
                        return;
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_enabled s07 OVERRIDE_0028D960 f_0028d960__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_IS_MUSIC_ENABLED);
            reply(c, v);
        };
        fake_destroy s08 OVERRIDE_002ADDE0 f_002adde0__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_DESTROY);
            reply(c, v);
        };
        fake_get_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_GET_TAG);
            reply(c, v);
        };
        fake_set_music s07 OVERRIDE_0028DEF0 f_0028def0__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_SET_MUSIC);
            reply(c, v);
        };
        fake_stop_song s08 OVERRIDE_002B3AC0 f_002b3ac0__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_STOP_SONG);
            reply(c, v);
        };
        fake_select s07 OVERRIDE_0028D488 f_0028d488__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_SELECT);
            reply(c, v);
        };
        fake_play s07 OVERRIDE_0028CF98 f_0028cf98__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_PLAY);
            reply(c, v);
        };
        fake_get_sed s08 OVERRIDE_002B4908 f_002b4908__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_GET_SED);
            reply(c, v);
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            record_t(c);
            let v = c.bus.read32(ANS + 4 * ID_ADD_TIMER);
            reply(c, v);
        };
        fake_get_handle s08 OVERRIDE_002B9F88 f_002b9f88__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_GET_HANDLE);
            reply(c, v);
        };
        fake_bank_in_use s13 OVERRIDE_003B65D0 f_003b65d0__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_BANK_IN_USE);
            reply(c, v);
        };
        fake_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            let v = c.bus.read32(ANS + 4 * ID_SND_UNLOCK);
            reply(c, v);
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            // Leave the argument registers alone: the real `SND_Lock` body does not touch
            // `a1`..`a3` either.
            let v = c.bus.read32(ANS + 4 * ID_SND_LOCK);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn mach(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64, 0);
        arm(c);
        r
    }

    /// Common scene for `RestartRaceMusic`: the `self + 0x118` player/monitor chain, the
    /// three 64-bit timer constants with distinct non-sign-extended high words, the answers
    /// cleared, the result/journal words cleared and the self words randomized.
    fn restart_scene(c: &mut Cpu, r: &mut Rng) {
        for i in 0..NANS {
            put32(c, ANS + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        put32(c, JOURNAL, 0);
        put32(c, SELF + AUDIO_PLAYER, PLAYER_OBJ);
        put32(c, PLAYER_OBJ, MON_BASE);
        let t0 = 0xa5a5_0000_0000_0000u64 | ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let t1 = 0x5a5a_0000_0000_0000u64 | ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let t2 = 0xc3c3_0000_0000_0000u64 | ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        put64(c, TIMER_0, t0);
        put64(c, TIMER_1, t1);
        put64(c, TIMER_2, t2);
        put32(c, SELF + AUDIO_530, r.next_u32());
        put32(c, SELF + AUDIO_5828, r.next_u32());
    }

    /// Branches: game music disabled (early return, one call); enabled with tag outside 1..3
    /// and 0x191 and `self + 0x530` set (early return after the three kill calls); tag in
    /// 1..3 or 0x191 or `self + 0x530` clear (the full stop/select/play/add-timer path, with
    /// varied sign-extended `GetCurrentSongSedValue` answers). 64 seeds cover all modes.
    #[test]
    fn ssx_audio_restart_race_music_boundary() {
        fakes::boundary(a_ssx_audio_restart_race_music, 64, &|c, seed| {
            c.pc = 0x0028_fae0;
            let mut r = mach(c, seed);
            restart_scene(c, &mut r);
            let mode = seed % 8;
            let enabled = mode >= 2;
            put32(c, ANS + 4 * ID_IS_MUSIC_ENABLED, enabled as u32);
            let sed_vals = [0u32, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x1234_5678];
            let sed = match seed % 8 {
                0 | 1 => r.next_u32(),
                _ => sed_vals[(seed / 8) as usize % sed_vals.len()],
            };
            put32(c, ANS + 4 * ID_GET_SED, sed);
            match mode {
                0 | 1 => {
                    // disabled: the remaining answers are irrelevant.
                    put32(c, SELF + AUDIO_530, r.next_u32());
                }
                2 => {
                    // not a transition tag, flag set: keep playing, early return.
                    put32(c, ANS + 4 * ID_GET_TAG, 0x12);
                    put32(c, SELF + AUDIO_530, 1 | (r.next_u32() & !1));
                }
                3 => {
                    // not a transition tag, flag clear: full restart path.
                    put32(c, ANS + 4 * ID_GET_TAG, 0x12);
                    put32(c, SELF + AUDIO_530, 0);
                }
                4 => {
                    // song tag 1, 2 or 3: transition, flag value irrelevant.
                    put32(
                        c,
                        ANS + 4 * ID_GET_TAG,
                        [1u32, 2, 3][(seed / 8) as usize % 3],
                    );
                    put32(c, SELF + AUDIO_530, r.next_u32() | 1);
                }
                5 => {
                    // Peak transition tag bypasses the flag test.
                    put32(c, ANS + 4 * ID_GET_TAG, SONG_TAG_PEAK_TRANSITION);
                    put32(c, SELF + AUDIO_530, 1);
                }
                6 => {
                    // other non-transition tags with the flag clear.
                    put32(
                        c,
                        ANS + 4 * ID_GET_TAG,
                        [0u32, 0xffff_ffff, 4, 0x190][(seed / 8) as usize % 4],
                    );
                    put32(c, SELF + AUDIO_530, 0);
                }
                _ => {
                    // transition tag with a set flag also proceeds.
                    put32(c, ANS + 4 * ID_GET_TAG, 2);
                    put32(c, SELF + AUDIO_530, r.next_u32() | 1);
                }
            }
            set_args(c, &[SELF]);
        });
    }

    /// Branches: bank entry state 1 (lock, get handle, bank-in-use check, unlock) and other
    /// states 0/2 (lock, unlock only); handle results sign-extended and `SND_BankIsInUse`
    /// answers 0, 1, 2 and -1 (only 1 is in use). Eight table indices and 64 seeds cover them.
    #[test]
    fn snd_bank_man_is_bank_in_use_boundary() {
        fn new(c: &mut Cpu) {
            a_snd_bank_man_is_bank_in_use(c);
            store_v0(c);
        }
        fakes::boundary(new, 64, &|c, seed| {
            c.pc = 0x002b_9f08;
            let mut r = mach(c, seed);
            put64(c, RESULT, 0);
            for i in 0..NANS {
                put32(c, ANS + 4 * i, 0);
            }
            put32(c, SELF + MAN_BANKS, TABLE);
            for i in 0..8u32 {
                let state = match (seed + i) % 3 {
                    0 => 1,
                    1 => 0,
                    _ => 2,
                };
                put32(c, TABLE + i * BANK_STRIDE, state);
                put32(c, TABLE + i * BANK_STRIDE + BANK_HANDLE, r.next_u32());
            }
            let idx = seed % 8;
            let handle = if (seed / 8) % 2 == 0 {
                r.next_u32()
            } else {
                r.next_u32() | 0x8000_0000
            };
            put32(c, ANS + 4 * ID_GET_HANDLE, handle);
            let in_use = match (seed / 8) % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => 0xffff_ffff,
            };
            put32(c, ANS + 4 * ID_BANK_IN_USE, in_use);
            set_args(c, &[SELF, idx]);
        });
    }

    /// No guest calls. Branches: bank entry state 1 (returns the handle word, sign-extended)
    /// and states 0/2 (returns -1). Six table entries and 48 seeds cover every index.
    #[test]
    fn snd_bank_man_get_bank_handle_boundary() {
        fn new(c: &mut Cpu) {
            a_snd_bank_man_get_bank_handle(c);
            store_v0(c);
        }
        fakes::boundary_mapped(
            new,
            48,
            &|c, seed| {
                c.pc = 0x002b_9f88;
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                put64(c, RESULT, 0);
                put32(c, SELF + MAN_BANKS, TABLE);
                for i in 0..6u32 {
                    let state = match (seed + i) % 3 {
                        0 => 1,
                        1 => 0,
                        _ => 2,
                    };
                    put32(c, TABLE + i * BANK_STRIDE, state);
                    let handle = match (seed + i) % 4 {
                        0 => 0x8000_0000 | (r.next_u32() & 0x7fff_ffff),
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, TABLE + i * BANK_STRIDE + BANK_HANDLE, handle);
                }
                let idx = seed % 6;
                set_args(c, &[SELF, idx]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

//! `src/ealib/seg_2b4578.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Streaming / sound DSP.

/// The sound block (`0x510000 - 0x5718`) holding the tick callback table.
#[allow(dead_code)]
pub(crate) const MIDI_BLOCK: u32 = 0x0050_a8e8;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use ssx3_ee_rt::cpu::sx;

    use crate::difftest::fakes::fake;

    use crate::difftest::DATA;

    use std::sync::atomic::AtomicUsize;

    // ------------------------------------------------------------ fake callees

    /// Control word of this module's gated fakes (in the machine's RAM, so it
    /// never leaks into another test even when tests share a process).
    pub(crate) const OC327_CTRL: u32 = DATA + 0x3e_0000;

    pub(crate) const OC327_MAGIC: u32 = 0x0c32_7f00;

    /// One forced result word per fake.
    pub(crate) const OC327_RET: u32 = DATA + 0x3e_0010;

    pub(crate) const RET_REFPACK: u32 = 0;

    /// A logging fake when this module's control word is set, otherwise
    /// whatever was installed before (chained, as `oc318` does).
    pub(crate) fn oc327_fake_gated(
        c: &mut Cpu,
        addr: u32,
        ret_idx: u32,
        prev: &AtomicUsize,
        fallback: fn(&mut Cpu),
    ) {
        if c.bus.read32(OC327_CTRL) == OC327_MAGIC {
            let ra = c.g[RA][0] as u32;
            fake(c, addr, ra);
            if c.pc == ra {
                // Sign-extended, as `abi::set_ret` leaves it: `-1` is a
                // meaningful result for the script lookup.
                c.g[V0][0] = sx(c.bus.read32(OC327_RET + 4 * ret_idx));
            }
            return;
        }
        crate::difftest::fakes::fall_back(c, prev, fallback)
    }

    macro_rules! oc327_hook {
        ($fake:ident, $prev:ident, $addr:expr, $ret:expr, $fallback:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                oc327_fake_gated(c, $addr, $ret, &$prev, $fallback);
            }
        };
    }
    pub(crate) use oc327_hook;

    oc327_hook!(
        oc327_fake_refpack,
        OC327_PREV_REFPACK,
        0x003b_4740,
        RET_REFPACK,
        ee::s13::f_003b4740__generated
    );

    pub(crate) fn oc327_install_refpack() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_003B4740),
            oc327_fake_refpack,
            &OC327_PREV_REFPACK,
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::Rng;
    use std::ptr::addr_of_mut;

    /// Gate word of this module's fakes (in each test machine's RAM), its magic.
    pub(crate) const CTRL: u32 = DATA + 0x21_1440;

    pub(crate) const MAGIC: u32 = 0x1144_c0de;

    /// Scripted results: 8 entries of `(target, v0, calls left, unused)`.
    pub(crate) const TAB: u32 = CTRL + 0x10;

    /// The sound channel and note tables get small random words, so the
    /// byte compares of the MIDI parsers take both arms.
    pub(crate) const STATE: u32 = 0x0050_a000;

    pub(crate) const STATE_WORDS: u32 = 0x800;

    /// Pointer argument for the MIDI parsers (a scratch word in the test RAM).
    pub(crate) const PTR: u32 = DATA + 0x200;

    pub(crate) const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;

    pub(crate) const NEXT_HANDLE_CHANNEL: u32 = 0x003b_aa00;

    /// A logged fake callee (may unwind) whose `v0` comes from the script.
    pub(crate) fn oc1144_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        for i in 0..8 {
            let at = TAB + 16 * i;
            if c.bus.read32(at) == target {
                let left = c.bus.read32(at + 8);
                let v = if left > 0 {
                    c.bus.write32(at + 8, left - 1);
                    c.bus.read32(at + 4)
                } else {
                    0
                };
                c.g[V0][0] = sx(v);
                return;
            }
        }
    }

    /// Script `v0` for calls to `target`: `value` for the next `times` calls,
    /// then 0.
    pub(crate) fn oc1144_script(c: &mut Cpu, target: u32, value: u32, times: u32) {
        for i in 0..8 {
            let at = TAB + 16 * i;
            let t = c.bus.read32(at);
            if t == 0 || t == target {
                c.bus.write32(at, target);
                c.bus.write32(at + 4, value);
                c.bus.write32(at + 8, times);
                return;
            }
        }
        panic!("oc1144 script full");
    }

    /// The gated fake of one callee: the gate on, it logs and scripts the
    /// call; off, it runs the body it replaced.
    macro_rules! oc1144_gated {
        ($name:ident, $prev:ident, $target:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(CTRL) == MAGIC {
                    return oc1144_fake(c, $target);
                }
                fakes::fall_back(c, &$prev, $gen)
            }
        };
    }
    #[allow(unused_imports)]
    pub(crate) use oc1144_gated;

    oc1144_gated!(
        oc1144_fake_handle_to_channel,
        OC1144_PREV_HANDLE_TO_CHANNEL,
        0x003b_a6e8,
        ee::s13::f_003ba6e8__generated
    );

    oc1144_gated!(
        oc1144_fake_next_handle,
        OC1144_PREV_NEXT_HANDLE,
        0x003b_aa00,
        ee::s13::f_003baa00__generated
    );

    oc1144_gated!(
        oc1144_fake_add_dsp,
        OC1144_PREV_ADD_DSP,
        0x003c_5068,
        ee::s13::f_003c5068__generated
    );

    oc1144_gated!(
        oc1144_fake_remove_dsp,
        OC1144_PREV_REMOVE_DSP,
        0x003c_5128,
        ee::s13::f_003c5128__generated
    );

    oc1144_gated!(
        oc1144_fake_midi_stop,
        OC1144_PREV_MIDI_STOP,
        0x003b_9920,
        ee::s13::f_003b9920__generated
    );

    oc1144_gated!(
        oc1144_fake_set_volume,
        OC1144_PREV_SET_VOLUME,
        0x003b_85f0,
        ee::s13::f_003b85f0__generated
    );

    oc1144_gated!(
        oc1144_fake_set_pan,
        OC1144_PREV_SET_PAN,
        0x003b_8c00,
        ee::s13::f_003b8c00__generated
    );

    oc1144_gated!(
        oc1144_fake_play,
        OC1144_PREV_PLAY,
        0x003b_6820,
        ee::s13::f_003b6820__generated
    );

    oc1144_gated!(
        oc1144_fake_key_off,
        OC1144_PREV_KEY_OFF,
        0x003c_7138,
        ee::s13::f_003c7138__generated
    );

    oc1144_gated!(
        oc1144_fake_set_pitch_bend,
        OC1144_PREV_SET_PITCH_BEND,
        0x003b_c6b8,
        ee::s13::f_003bc6b8__generated
    );

    oc1144_gated!(
        oc1144_fake_midi_to_volume,
        OC1144_PREV_MIDI_TO_VOLUME,
        0x003b_c570,
        ee::s13::f_003bc570__generated
    );

    pub(crate) fn oc1144_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003BA6E8),
            oc1144_fake_handle_to_channel,
            &OC1144_PREV_HANDLE_TO_CHANNEL,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003BAA00),
            oc1144_fake_next_handle,
            &OC1144_PREV_NEXT_HANDLE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C5068),
            oc1144_fake_add_dsp,
            &OC1144_PREV_ADD_DSP,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C5128),
            oc1144_fake_remove_dsp,
            &OC1144_PREV_REMOVE_DSP,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B9920),
            oc1144_fake_midi_stop,
            &OC1144_PREV_MIDI_STOP,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B85F0),
            oc1144_fake_set_volume,
            &OC1144_PREV_SET_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B8C00),
            oc1144_fake_set_pan,
            &OC1144_PREV_SET_PAN,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B6820),
            oc1144_fake_play,
            &OC1144_PREV_PLAY,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003C7138),
            oc1144_fake_key_off,
            &OC1144_PREV_KEY_OFF,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003BC6B8),
            oc1144_fake_set_pitch_bend,
            &OC1144_PREV_SET_PITCH_BEND,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003BC570),
            oc1144_fake_midi_to_volume,
            &OC1144_PREV_MIDI_TO_VOLUME,
        );
    }

    /// A machine for one seed: the callee fakes hooked and gated on, the
    /// sound tables randomised, the handle lookup scripted (`seed % 3`
    /// picks a missing handle, channel 0 or a random channel) and the next
    /// handle scripted for `seed % 3` calls. `pc` at the function's entry.
    pub(crate) fn oc1144_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        oc1144_install_fakes();
        let mut r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(CTRL, MAGIC);
        for i in 0..STATE_WORDS {
            c.bus.write32(STATE + 4 * i, r.next_u32() % 4);
        }
        let channel = match seed % 3 {
            0 => u32::MAX,
            1 => 0,
            _ => r.next_u32() % 16,
        };
        oc1144_script(c, HANDLE_TO_CHANNEL, channel, u32::MAX);
        oc1144_script(c, NEXT_HANDLE_CHANNEL, 1, seed % 3);
        c.pc = entry;
        r
    }

    pub(crate) fn oc1144_args(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) {
        c.g[A0][0] = a0 as u64;
        c.g[A1][0] = a1 as u64;
        c.g[A2][0] = a2 as u64;
        c.g[A3][0] = a3 as u64;
    }
}

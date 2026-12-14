//! `src/fe/ovstatemission.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// FE state machine: multiplayer circuit screen creation.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use ssx3_ee as ee;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) fn str_hash(c: &mut Cpu, addr: u32) -> u64 {
        const RET: u32 = 0x0012_3450;
        c.g[A0][0] = sx(addr);
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_7670;
        ssx3_ee_rt::funcs::call_indirect(c, 0x0031_7670);
        assert_eq!(c.pc, RET, "StrHash did not return");
        c.g[V0][0]
    }

    // --------------------------------------------------------------- sound

    // ------------------------------------------------------ front-end state

    // --------------------------------------------------------------- FE states

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of the oc861 fakes (clear of the fake call log at DATA+0x100000).
    pub(crate) const OC861_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC861_MAGIC: u32 = 0x0c86_1001;

    /// Per-callee forced results: one word per fake (value + 1; 0 = none).
    pub(crate) const OC861_FORCE: u32 = DATA + 0x20_1000;

    /// Fixture objects.
    pub(crate) const OC861_STATE: u32 = DATA + 0x21_0000;

    pub(crate) fn oc861_mail(addr: u32) -> u32 {
        OC861_FORCE + (addr & 0xfff) * 4
    }

    pub(crate) fn oc861_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc861_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc861_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC861_CTRL) != OC861_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc861_fake_call(c, $addr);
                }
            )*
            fn oc861_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc861_fakes!(
        (
            oc861_fake_39e2a0,
            OC861_PREV_39E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            oc861_fake_39f400,
            OC861_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039_f400
        ),
        (
            oc861_fake_39a708,
            OC861_PREV_39A708,
            ee::s13::OVERRIDE_0039A708,
            ee::s13::f_0039a708__generated,
            0x0039_a708
        ),
        (
            oc861_fake_317670,
            OC861_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc861_fake_39c778,
            OC861_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            oc861_fake_39c870,
            OC861_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc861_fake_14dc80,
            OC861_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc861_fake_14dd58,
            OC861_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc861_fake_146e98,
            OC861_PREV_146E98,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x0014_6e98
        ),
        (
            oc861_fake_146008,
            OC861_PREV_146008,
            ee::s01::OVERRIDE_00146008,
            ee::s01::f_00146008__generated,
            0x0014_6008
        ),
        (
            oc861_fake_1a38c0,
            OC861_PREV_1A38C0,
            ee::s03::OVERRIDE_001A38C0,
            ee::s03::f_001a38c0__generated,
            0x001a_38c0
        ),
    );

    /// A machine whose callees are the gated fakes (`calls`: how many fake calls
    /// the function makes at most, for the unwind index).
    pub(crate) fn oc861_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc861_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC861_CTRL, OC861_MAGIC);
        r
    }
}

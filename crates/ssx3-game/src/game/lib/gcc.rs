//! `src/lib/gcc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::sp;
use crate::call::Callee;
use crate::call::Frame;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0041_2d4c,
        eh_store_typeinfo_412d4c,
        "eh_store_typeinfo_412d4c",
    ),
    (
        0x0041_2dcc,
        eh_store_typeinfo_412dcc,
        "eh_store_typeinfo_412dcc",
    ),
];

// ---------------------------------------------------------------------------
// Direct-call targets (the readable aliases, which dispatch through the
// generated override slots).

pub(crate) const ABORT: Callee = Callee {
    addr: 0x0041_8790,
    f: ssx3_ee::s15::abort,
};

pub(crate) const MALLOC: Callee = Callee {
    addr: 0x0041_88c0,
    f: ssx3_ee::s15::malloc,
};

pub(crate) const FREE: Callee = Callee {
    addr: 0x0041_8910,
    f: ssx3_ee::s15::free,
};

// ---------------------------------------------------------------------------
// Frame helpers (the generator emits a mix of `sd`/`ld` and `sq`/`lq`).

#[inline]
pub(crate) fn frame_sd(c: &mut Cpu, f: Frame, off: u32, v: u64) {
    Addr(f.at(c, off)).sd(c, v);
}

#[inline]
pub(crate) fn frame_ld(c: &mut Cpu, f: Frame, off: u32) -> u64 {
    Addr(f.at(c, off)).ld(c)
}

// ---------------------------------------------------------------------------
// Global constructor/destructor walks.

// ---------------------------------------------------------------------------
// `__tf*` lazy type_info singletons.

// ---------------------------------------------------------------------------
// newlib bignum / bit helpers.

#[cfg(test)]
pub(crate) const FLOATDIDF: Callee = Callee {
    addr: 0x0041_1438,
    f: ssx3_ee::s15::f_00411438,
};

// ---------------------------------------------------------------------------
// __kernel_tanf

// ---------------------------------------------------------------------------
// __floatsidf (0x412550)

// ---------------------------------------------------------------------------
// __fixunsdfsi (0x4126a0)

// ---------------------------------------------------------------------------
// __floatdidf (0x411438)

// ---------------------------------------------------------------------------
// __ieee754_log (0x40db58, fdlibm e_log.c on the soft-float double ABI)

#[cfg(test)]
pub(crate) const IEEE_LOG_DIVDF3: Callee = Callee {
    addr: 0x0041_2280,
    f: ee::s15::__divdf3,
};

pub(crate) mod callee {

    /// `__throw` (generated; the slot runs the hand port after install).
    pub(crate) const THROW: Callee = Callee {
        addr: 0x0041_0f48,
        f: ee::s15::f_00410f48,
    };

    /// `__cp_push_exception` (installed slot).
    pub(crate) const CP_PUSH_EXCEPTION: Callee = Callee {
        addr: 0x0041_2998,
        f: ee::s15::f_00412998,
    };

    /// `decode_uleb128` (installed slot).
    pub(crate) const DECODE_ULEB128: Callee = Callee {
        addr: 0x0041_3b38,
        f: ee::s15::f_00413b38,
    };

    use super::ee;
    use super::Callee;
}

// ---------------------------------------------------------------------------
// __dynamic_cast (0x00415840)

// ---------------------------------------------------------------------------
// __ieee754_log10 (0x0041f9d8)

pub(crate) mod throw_save {}

// ---------------------------------------------------------------------------
// 0x0040fcb0 __divdi3

/// Native resume of `divdi3` (converted from the `entries` body): any entry
/// other than 0x0040fcb0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// __ieee754_log_2 (0x41f3a8): the game's second copy of fdlibm's e_log.c on
// the soft-float double ABI. Same algorithm and calls as `__ieee754_log`
// (0x40db58), but every constant except -inf is built in a1 with lui/ori/dsll
// instead of loaded from the .lit pool, the callee-saved registers are kept
// whole (`sq`), and the two `k != 0` general tails are not merged.
#[cfg(test)]
pub(crate) const IEEE_LOG_ONE: u64 = 0x3ff0_0000_0000_0000;

#[cfg(test)]
/// The .lit word holding -inf (`-two54 / zero`, folded by the compiler).
pub(crate) const IEEE_LOG_2_NEG_INF: u32 = 0x004a_0000 - 0x5790;

/// Stores the type-info word `S2 - 0x6748` at the stack slot and tail-jumps
/// to `target` through the function table (the bodies of 0x412d4c and
/// 0x412dcc differ only in that target).
pub(crate) fn eh_store_typeinfo_and_call(c: &mut Cpu, target: u32) {
    c.cycles += 3;
    let info = sx((c.g[S2][0] as u32).wrapping_sub(0x6748));
    c.g[V0][0] = info;
    let slot = sp(c);
    c.sw(slot, info);
    c.pc = target;
    call_indirect(c, target);
}

/// Store the type-info word, then tail-jump to the throw in 0x412d08 (0x412d4c).
pub fn eh_store_typeinfo_412d4c(c: &mut Cpu) {
    eh_store_typeinfo_and_call(c, 0x0041_2d10);
}

/// Store the type-info word, then tail-jump to the throw in 0x412d88 (0x412dcc).
pub fn eh_store_typeinfo_412dcc(c: &mut Cpu) {
    eh_store_typeinfo_and_call(c, 0x0041_2d90);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // -------------------------------------------------------- ctor/dtor walks

    // ------------------------------------------------------------- singletons

    // ----------------------------------------------------------- type_info dtor

    // --------------------------------------------------------- malloc lock

    // -------------------------------------------------------------- __muldf3

    use crate::difftest::elf_image;

    use crate::difftest::events::driven;

    use ssx3_ee_rt::Cpu;

    // ---------------------------------------------------------- __ieee754_logf

    // -------------------------------------------------------------- __adddf3

    pub(crate) use crate::game::object::debouncenode::crowd_man3d_save_state;

    pub(crate) use crate::game::ui::focusman::focus_man_save_state;

    pub(crate) const FOCUS: u32 = DATA;

    pub(crate) const FOCUS_STREAM: u32 = DATA + 0x400;

    pub(crate) const FOCUS_STREAM_VT: u32 = DATA + 0x500;

    /// A FocusMan with 0..4 entries (sometimes a negative count) and 0..4
    /// values, and a stream whose Write (+0xc) and WriteInt (+0x2c) are fakes.
    pub(crate) fn focus_man_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        let mut r = machine(c, seed, 0x0010_3480, calls);
        c.pc = 0x0010_3480;
        let count = match seed % 5 {
            0 => 0,
            1 => 0xffff_fffe,
            _ => 1 + r.next_u32() % 4,
        };
        let values = match seed % 7 {
            0 => 0,
            1 => 0x8000_0000,
            _ => 1 + r.next_u32() % 4,
        };
        c.bus
            .write32(FOCUS + crate::game::ui::focusman::FOCUS_COUNT, count);
        c.bus
            .write32(FOCUS + crate::game::ui::focusman::FOCUS_VALUE_COUNT, values);
        for i in 0..4 {
            c.bus.write32(
                FOCUS + crate::game::ui::focusman::FOCUS_VALUES + 4 * i,
                r.next_u32(),
            );
        }
        c.bus.write32(FOCUS_STREAM, FOCUS_STREAM_VT);
        c.bus
            .write16(FOCUS_STREAM_VT + 0x8, (r.next_u32() % 0x40) as u16 & !3);
        c.bus.write32(FOCUS_STREAM_VT + 0xc, FAKE);
        c.bus
            .write16(FOCUS_STREAM_VT + 0x28, (r.next_u32() % 0x40) as u16 & !3);
        c.bus.write32(FOCUS_STREAM_VT + 0x2c, FAKE + 0x10);
        c.g[A0][0] = sx(FOCUS);
        c.g[A1][0] = sx(FOCUS_STREAM);
        r
    }

    driven!(
        focus_man_save_state_gen_driven,
        ee::s00::f_00103480__generated
    );

    driven!(focus_man_save_state_hand_driven, focus_man_save_state);

    /// `FocusMan_SaveState` with events due at the loops' back edges.
    #[test]
    fn focus_man_save_state_events_match() {
        check_events(
            focus_man_save_state_gen_driven,
            focus_man_save_state_hand_driven,
            96,
            &|c, seed| {
                let mut r = focus_man_setup(c, seed | 2, 0);
                let mode = schedule(c, &mut r, seed, 0x0010_3480);
                c.next_event = c.cycles + 30 + (r.next_u32() % 40) as u64;
                mode
            },
        );
    }

    pub(crate) const CROWD: u32 = DATA;

    pub(crate) const CROWD_STREAM: u32 = DATA + 0x1000;

    pub(crate) const CROWD_STREAM_VT: u32 = DATA + 0x1100;

    /// Five crowd groups, used (random id) or unused (-1), and a stream
    /// whose Write (+0xc) is a fake.
    pub(crate) fn crowd_man3d_save_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        let mut r = machine(c, seed, 0x0034_41a8, calls);
        c.pc = 0x0034_41a8;
        for g in 0..5 {
            let id = if (seed >> g) & 1 == 0 || seed % 5 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() % 64
            };
            c.bus.write32(
                CROWD
                    + g * crate::game::object::debouncenode::CROWD_GROUP_SIZE
                    + crate::game::object::debouncenode::CROWD_GROUP_ID,
                id,
            );
        }
        c.bus.write32(CROWD_STREAM, CROWD_STREAM_VT);
        c.bus
            .write16(CROWD_STREAM_VT + 0x8, (r.next_u32() % 0x40) as u16 & !3);
        c.bus.write32(CROWD_STREAM_VT + 0xc, FAKE);
        c.g[A0][0] = sx(CROWD);
        c.g[A1][0] = sx(CROWD_STREAM);
        r
    }

    driven!(
        crowd_man3d_save_state_gen_driven,
        ee::s11::f_003441a8__generated
    );

    driven!(crowd_man3d_save_state_hand_driven, crowd_man3d_save_state);

    /// `CrowdMan3d_SaveState` with events due at the loop's back edge.
    #[test]
    fn crowd_man3d_save_state_events_match() {
        check_events(
            crowd_man3d_save_state_gen_driven,
            crowd_man3d_save_state_hand_driven,
            96,
            &|c, seed| {
                let mut r = crowd_man3d_save_setup(c, seed, 0);
                let mode = schedule(c, &mut r, seed, 0x0034_41a8);
                c.next_event = c.cycles + 20 + (r.next_u32() % 60) as u64;
                mode
            },
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::require_paths;
    use std::ptr::addr_of_mut;

    pub(crate) const IEEE_LOG_2_ENTRY: u32 = 0x0041_f3a8;

    pub(crate) const IEEE_LOG_2_SEEDS: u32 = 400;

    /// Gate word of the path meters (outside the image, the stack and the fake log).
    pub(crate) const IEEE_LOG_2_TEST_METER: u32 = DATA + 0x20_0000;

    pub(crate) const IEEE_LOG_2_TEST_METER_MAGIC: u32 = 0x4c06_f3a8;

    /// The first high-word mantissa at or past sqrt(2)'s (x is halved).
    pub(crate) const IEEE_LOG_2_TEST_SQRT2_HM: u64 = 0x6a09c;

    /// High-word mantissas at the edges of the `i > 0` window and the sqrt(2) cut.
    pub(crate) const IEEE_LOG_2_TEST_EDGES: [u64; 10] = [
        0x6147a, 0x61479, 0x6b851, 0x6b852, 0x6a09b, 0x6a09c, 1, 2, 0xffffd, 0x6a09e,
    ];

    /// High-word mantissas with |f| < 2^-20.
    pub(crate) const IEEE_LOG_2_TEST_TINY: [u64; 3] = [0, 0xffffe, 0xfffff];

    /// Own cycles of every arm (soft-float helpers metered out), from the
    /// generated block charges.
    pub(crate) const IEEE_LOG_2_TEST_PATHS: [u64; 12] = [
        41,  // +-0: -inf
        47,  // x < 0: NaN
        42,  // inf / NaN: x + x
        76,  // x == 1: 0
        101, // |f| < 2^-20, f == 0, k != 0
        100, // |f| < 2^-20, f != 0, k == 0
        127, // |f| < 2^-20, f != 0, k != 0
        202, // i > 0, k == 0
        227, // i > 0, k != 0
        190, // i <= 0, k == 0
        217, // i <= 0, k != 0
        // Subnormal (+15): this build's soft-float reads a zero exponent as zero
        // (`gcc::unpack_d`), so `x * two54` is 0 and every subnormal takes the f == 0
        // arm; the subnormal tiny-f (142) and i > 0 / i <= 0 (242 / 232) arms cannot run.
        116,
    ];

    /// Path meters on the six soft-float helpers: with the gate word set a
    /// helper runs as before and then takes back the cycles it charged, so a
    /// run's total is the cost of `__ieee754_log_2`'s own blocks. Gate off:
    /// whatever the slot held before.
    macro_rules! ieee_log_2_meters {
        ($($meter:ident: $slot:ident, $generated:ident;)*) => {
            $(
                pub(crate) fn $meter(c: &mut Cpu) {
                    let prev = fakes::prev_cell($meter);
                    if c.bus.read32(IEEE_LOG_2_TEST_METER) != IEEE_LOG_2_TEST_METER_MAGIC {
                        return fakes::fall_back(c, prev, ee::s15::$generated);
                    }
                    let start = c.cycles;
                    fakes::fall_back(c, prev, ee::s15::$generated);
                    c.cycles = start;
                }
            )*

            pub(crate) fn ieee_log_2_meters_install() {
                $(fakes::hook(addr_of_mut!(ee::s15::$slot), $meter, fakes::prev_cell($meter));)*
            }
        };
    }

    ieee_log_2_meters! {
        ieee_log_2_meter_adddf3: OVERRIDE_00411F18, f_00411f18__generated;
        ieee_log_2_meter_subdf3: OVERRIDE_00411F70, f_00411f70__generated;
        ieee_log_2_meter_muldf3: OVERRIDE_00411FD8, f_00411fd8__generated;
        ieee_log_2_meter_divdf3: OVERRIDE_00412280, f_00412280__generated;
        ieee_log_2_meter_cmpdf2: OVERRIDE_00412500, f_00412500__generated;
        ieee_log_2_meter_floatsidf: OVERRIDE_00412550, f_00412550__generated;
    }

    pub(crate) fn ieee_log_2_test_bits(e: u64, hm: u64, lo: u32) -> u64 {
        e << 52 | hm << 32 | lo as u64
    }

    /// A high-word mantissa in one of the four regions: i > 0 below and above
    /// the sqrt(2) cut, i <= 0 below and above it (|f| < 2^-20 left out).
    pub(crate) fn ieee_log_2_test_region(r: &mut Rng, region: u32) -> u64 {
        let (lo, hi) = match region {
            0 => (0x6147a, IEEE_LOG_2_TEST_SQRT2_HM),
            1 => (IEEE_LOG_2_TEST_SQRT2_HM, 0x6b852),
            2 => (1, 0x6147a),
            _ => (0x6b852, 0xffffe),
        };
        lo + r.next_u32() as u64 % (hi - lo)
    }

    /// The exponent field for case 0 (k == 0), 1 (any other) or 2 (the
    /// smallest or largest normal, `side`).
    pub(crate) fn ieee_log_2_test_exp(r: &mut Rng, hm: u64, case: u32, side: u32) -> u64 {
        let k_zero = if hm >= IEEE_LOG_2_TEST_SQRT2_HM {
            0x3fe
        } else {
            0x3ff
        };
        match case {
            0 => k_zero,
            1 => {
                let e = 1 + (r.next_u32() % 0x7fe) as u64;
                if e == k_zero {
                    e + 1
                } else {
                    e
                }
            }
            _ => [1, 0x7fe][side as usize],
        }
    }

    /// A subnormal whose scaled high-word mantissa is `hm` (top bit at 21..51).
    pub(crate) fn ieee_log_2_test_subnormal(r: &mut Rng, hm: u64, lo: u32) -> u64 {
        let top = 21 + r.next_u32() % 31;
        let mantissa = hm << 32 | lo as u64;
        1u64 << top | mantissa >> (52 - top)
    }

    /// x for `seed`: the phase is `seed % 8`, its cases the digits of `seed / 8`.
    pub(crate) fn ieee_log_2_test_x(r: &mut Rng, seed: u32) -> u64 {
        let d = seed / 8;
        let lo = r.next_u32();
        match seed % 8 {
            // +-0
            0 => ((d % 2) as u64) << 63,
            // x < 0: normal, subnormal, -inf, -NaN, -1
            1 => {
                let magnitude = match d % 5 {
                    0 => {
                        let e = 1 + (r.next_u32() % 0x7fe) as u64;
                        ieee_log_2_test_bits(e, (r.next_u32() % 0x10_0000) as u64, lo)
                    }
                    1 => ieee_log_2_test_bits(0, (r.next_u32() % 0x10_0000) as u64, lo | 1),
                    2 => ieee_log_2_test_bits(0x7ff, 0, 0),
                    3 => ieee_log_2_test_bits(0x7ff, 0x8_0000, lo),
                    _ => IEEE_LOG_ONE,
                };
                1 << 63 | magnitude
            }
            // inf, NaNs (quiet, low word only, all ones)
            2 => match d % 4 {
                0 => ieee_log_2_test_bits(0x7ff, 0, 0),
                1 => ieee_log_2_test_bits(0x7ff, 0x8_0000, lo),
                2 => ieee_log_2_test_bits(0x7ff, 0, lo | 1),
                _ => 0x7fff_ffff_ffff_ffff,
            },
            // Subnormals: a power of two, |f| < 2^-20, both i arms, edges
            3 => match d % 5 {
                0 => 1 << (r.next_u32() % 52),
                1 => {
                    let hm = IEEE_LOG_2_TEST_TINY[(d / 5 % 3) as usize];
                    ieee_log_2_test_subnormal(r, hm, lo | 0x8000_0000)
                }
                2 => {
                    let hm = ieee_log_2_test_region(r, d / 5 % 2);
                    ieee_log_2_test_subnormal(r, hm, lo)
                }
                3 => {
                    let hm = ieee_log_2_test_region(r, 2 + d / 5 % 2);
                    ieee_log_2_test_subnormal(r, hm, lo)
                }
                _ => [0x000f_ffff_ffff_ffff, (lo | 1) as u64][(d / 5 % 2) as usize],
            },
            // Powers of two: 1 (k == 0), then k != 0
            4 => {
                let e = match d % 6 {
                    0 => 0x3ff,
                    1 => 0x3fe,
                    2 => 0x400,
                    3 => 1,
                    4 => 0x7fe,
                    _ => {
                        let e = 1 + (r.next_u32() % 0x7fe) as u64;
                        if e == 0x3ff {
                            0x3fd
                        } else {
                            e
                        }
                    }
                };
                e << 52
            }
            // |f| < 2^-20, f != 0, crossed with k
            5 => {
                let hm = IEEE_LOG_2_TEST_TINY[(d % 3) as usize];
                let e = ieee_log_2_test_exp(r, hm, d / 3 % 3, d / 9 % 2);
                ieee_log_2_test_bits(e, hm, lo | 1)
            }
            // The four mantissa regions crossed with k
            6 => {
                let hm = ieee_log_2_test_region(r, d % 4);
                let e = ieee_log_2_test_exp(r, hm, d / 4 % 3, d / 12 % 2);
                ieee_log_2_test_bits(e, hm, lo)
            }
            // The region edges crossed with k
            _ => {
                let hm = IEEE_LOG_2_TEST_EDGES[(d % 10) as usize];
                let e = ieee_log_2_test_exp(r, hm, d / 10 % 3, d / 30 % 2);
                ieee_log_2_test_bits(e, hm, lo)
            }
        }
    }

    /// Scrambled registers, the game image (soft-float's NaN constant), x in
    /// a0; the -inf word overwritten with a value only it holds (the pool has
    /// another -inf at 0x4a0000 - 0x6ef0). `metered` turns the path meters on.
    pub(crate) fn ieee_log_2_setup(c: &mut Cpu, seed: u32, metered: bool) {
        let mut r = machine(c, seed, 0x41_f3a8, 0);
        elf_image(c);
        c.bus.write64(
            IEEE_LOG_2_NEG_INF,
            0xfff0_0000_0000_0000 | (seed as u64) << 4 | 0xd,
        );
        c.pc = IEEE_LOG_2_ENTRY;
        c.g[A0][0] = ieee_log_2_test_x(&mut r, seed);
        if metered {
            ieee_log_2_meters_install();
            c.bus
                .write32(IEEE_LOG_2_TEST_METER, IEEE_LOG_2_TEST_METER_MAGIC);
        }
    }

    /// The same seeds reach all fifteen arms (own cycles, helpers metered out).
    #[test]
    fn ieee754_log_2_paths() {
        require_paths(
            ee::s15::f_0041f3a8__generated,
            IEEE_LOG_2_SEEDS,
            &IEEE_LOG_2_TEST_PATHS,
            &|c, seed| ieee_log_2_setup(c, seed, true),
        );
    }

    /// Gate words of the test fakes (each in the machine's own RAM).
    pub(crate) const OC1593_POP_GATE: u32 = DATA + 0x3b_0000;

    pub(crate) const OC1593_THROW_GATE: u32 = DATA + 0x3b_0010;

    pub(crate) const OC1593_TERM_GATE: u32 = DATA + 0x3b_0020;

    pub(crate) const OC1593_BAD_CAST_GATE: u32 = DATA + 0x3b_0030;

    pub(crate) const OC1593_PRINT_GATE: u32 = DATA + 0x3b_0040;

    pub(crate) const OC1593_POP_MAGIC: u32 = 0x1593_0001;

    pub(crate) const OC1593_THROW_MAGIC: u32 = 0x1593_0002;

    pub(crate) const OC1593_TERM_MAGIC: u32 = 0x1593_0003;

    pub(crate) const OC1593_BAD_CAST_MAGIC: u32 = 0x1593_0004;

    pub(crate) const OC1593_PRINT_MAGIC: u32 = 0x1593_0005;

    /// A pc that is not a return address: the callee unwinds.
    pub(crate) const OC1593_UNWIND_PC: u32 = 0xdead_0040;

    /// Logs a call to `target` and returns to `ra`, or unwinds when the
    /// mailbox at `gate + 4` is set. With the gate off it runs what the slot
    /// held before the test hooked it.
    pub(crate) fn oc1593_return_fake(
        c: &mut Cpu,
        gate: u32,
        magic: u32,
        target: u32,
        me: fn(&mut Cpu),
        generated: fn(&mut Cpu),
    ) {
        if c.bus.read32(gate) != magic {
            return fakes::fall_back(c, fakes::prev_cell(me), generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.bus.read32(gate + 4) != 0 {
            c.pc = OC1593_UNWIND_PC;
        }
    }

    /// Gated fake of `__cp_pop_exception` (0x412a28).
    pub(crate) fn oc1593_fake_pop(c: &mut Cpu) {
        oc1593_return_fake(
            c,
            OC1593_POP_GATE,
            OC1593_POP_MAGIC,
            0x0041_2a28,
            oc1593_fake_pop,
            ee::s15::f_00412a28__generated,
        )
    }

    /// Gated fake of `terminate` (0x412800).
    pub(crate) fn oc1593_fake_term(c: &mut Cpu) {
        oc1593_return_fake(
            c,
            OC1593_TERM_GATE,
            OC1593_TERM_MAGIC,
            0x0041_2800,
            oc1593_fake_term,
            ee::s15::f_00412800__generated,
        )
    }

    /// Gated fake of `__throw_bad_cast` (0x412cd8).
    pub(crate) fn oc1593_fake_bad_cast(c: &mut Cpu) {
        oc1593_return_fake(
            c,
            OC1593_BAD_CAST_GATE,
            OC1593_BAD_CAST_MAGIC,
            0x0041_2cd8,
            oc1593_fake_bad_cast,
            ee::s15::f_00412cd8__generated,
        )
    }

    /// Gated fake of `print_f` (0x421530).
    pub(crate) fn oc1593_fake_print(c: &mut Cpu) {
        oc1593_return_fake(
            c,
            OC1593_PRINT_GATE,
            OC1593_PRINT_MAGIC,
            0x0042_1530,
            oc1593_fake_print,
            ee::s15::f_00421530__generated,
        )
    }

    /// Gated fake of `__throw` (0x410f48): always unwinds, so the dispatcher
    /// resumes of the landing pads return at their first throw.
    pub(crate) fn oc1593_fake_throw(c: &mut Cpu) {
        if c.bus.read32(OC1593_THROW_GATE) != OC1593_THROW_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1593_fake_throw),
                ee::s15::f_00410f48__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0041_0f48, ra);
        c.pc = OC1593_UNWIND_PC;
    }

    pub(crate) fn oc1593_hook_all() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00412A28),
            oc1593_fake_pop,
            fakes::prev_cell(oc1593_fake_pop),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00412800),
            oc1593_fake_term,
            fakes::prev_cell(oc1593_fake_term),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00412CD8),
            oc1593_fake_bad_cast,
            fakes::prev_cell(oc1593_fake_bad_cast),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00421530),
            oc1593_fake_print,
            fakes::prev_cell(oc1593_fake_print),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00410F48),
            oc1593_fake_throw,
            fakes::prev_cell(oc1593_fake_throw),
        );
    }

    /// Arms the gates; `unwind` makes the pop, terminate and print fakes unwind.
    pub(crate) fn oc1593_arm(c: &mut Cpu, unwind: bool) {
        for (gate, magic) in [
            (OC1593_POP_GATE, OC1593_POP_MAGIC),
            (OC1593_THROW_GATE, OC1593_THROW_MAGIC),
            (OC1593_TERM_GATE, OC1593_TERM_MAGIC),
            (OC1593_BAD_CAST_GATE, OC1593_BAD_CAST_MAGIC),
            (OC1593_PRINT_GATE, OC1593_PRINT_MAGIC),
        ] {
            c.bus.write32(gate, magic);
            c.bus.write32(gate + 4, unwind as u32);
        }
    }

    /// The store of the type-info word and the tail jump into the throw of
    /// 0x412d08 (resumed at 0x412d10, unwinding).
    #[test]
    fn eh_store_typeinfo_412d4c_matches() {
        oc1593_hook_all();
        check(
            ee::s15::f_00412d4c__generated,
            eh_store_typeinfo_412d4c,
            150,
            &|c, seed| {
                let _ = machine(c, seed, 0x0041_2d4c, 0);
                c.pc = 0x0041_2d4c;
                oc1593_arm(c, false);
            },
        );
    }

    /// The same shape, tail-jumping into the throw of 0x412d88 (at 0x412d90).
    #[test]
    fn eh_store_typeinfo_412dcc_matches() {
        oc1593_hook_all();
        check(
            ee::s15::f_00412dcc__generated,
            eh_store_typeinfo_412dcc,
            150,
            &|c, seed| {
                let _ = machine(c, seed, 0x0041_2dcc, 0);
                c.pc = 0x0041_2dcc;
                oc1593_arm(c, false);
            },
        );
    }
}

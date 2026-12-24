//! `src/fe/feridermanager.cpp`: hand-written replacements (moved from the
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
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Front-end module: preview visibility.

// ---------------------------------------------------------------------------
// Front end: preview characters.

// ---------------------------------------------------------------------------
// Rider previews: two slots 0xce0 bytes apart.

// ---------------------------------------------------------------------------
// FE module teardown, text scroll and group focus.

// ---------------------------------------------------------------------------
// Front-end rider preview.

// ---------------------------------------------------------------------------
// Rider preview bones.

// ---------------------------------------------------------------------------
// Irradiance_AddCameraRelativeLight (0x389cb8).

// ---------------------------------------------------------------------------
// FEModule_RiderPreviewApplyTransform (0x19f2d0)

// ---------------------------------------------------------------------------
// FEModule_RiderPreviewRender (0x19ee88)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use crate::difftest::fakes::covered;

    use std::sync::atomic::AtomicUsize;

    use crate::difftest::elf_image;
    use crate::difftest::fakes;

    // -- FEModule_RiderPreviewPollTextures -------------------------------

    /// Gated fakes (the suite runs tests in parallel): a fake runs only while
    /// this magic is in the machine's RAM, else the body its slot held.
    pub(crate) const OC781_CTRL: u32 = DATA + 0x2b_0000;

    pub(crate) const OC781_MAGIC: u32 = 0x0781_c001;

    /// Per-callee forced results, one word per fake at `OC781_MAIL + (addr & 0xffffc)`.
    pub(crate) const OC781_MAIL: u32 = DATA + 0x2c_0000;

    /// Result table of the texture-slot fake (0x19cce8: 8 words, indexed by
    /// the id argument & 7).
    pub(crate) const OC781_TABLES: u32 = OC781_CTRL + 0x100;

    pub(crate) fn oc781_mail(addr: u32) -> u32 {
        OC781_MAIL + (addr & 0xf_fffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (else the fake's pointer) unless it unwound.
    pub(crate) fn oc781_fake_body(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let mail = c.bus.read32(oc781_mail(addr));
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            0x0019_cce8 => c.g[V0][0] = sx(c.bus.read32(OC781_TABLES + 4 * (a2 & 7))),
            _ if mail != 0 => c.g[V0][0] = sx(mail.wrapping_sub(3)),
            _ => {}
        }
    }

    macro_rules! oc781_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC781_CTRL) != OC781_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc781_fake_body(c, $addr);
                }
            )*
            pub(crate) fn oc781_install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc781_fakes!(
        (
            oc781_fake_14dc80,
            OC781_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc781_fake_14dd58,
            OC781_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc781_fake_14bdb8,
            OC781_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc781_fake_14d988,
            OC781_PREV_14D988,
            ee::s01::OVERRIDE_0014D988,
            ee::s01::f_0014d988__generated,
            0x0014_d988
        ),
        (
            oc781_fake_14d998,
            OC781_PREV_14D998,
            ee::s01::OVERRIDE_0014D998,
            ee::s01::f_0014d998__generated,
            0x0014_d998
        ),
        (
            oc781_fake_14b988,
            OC781_PREV_14B988,
            ee::s01::OVERRIDE_0014B988,
            ee::s01::f_0014b988__generated,
            0x0014_b988
        ),
        (
            oc781_fake_19cce8,
            OC781_PREV_19CCE8,
            ee::s03::OVERRIDE_0019CCE8,
            ee::s03::f_0019cce8__generated,
            0x0019_cce8
        ),
        (
            oc781_fake_19da10,
            OC781_PREV_19DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10
        ),
        (
            oc781_fake_19cd38,
            OC781_PREV_19CD38,
            ee::s03::OVERRIDE_0019CD38,
            ee::s03::f_0019cd38__generated,
            0x0019_cd38
        ),
        (
            oc781_fake_19dc20,
            OC781_PREV_19DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            oc781_fake_418ef8,
            OC781_PREV_418EF8,
            ee::s15::OVERRIDE_00418EF8,
            ee::s15::f_00418ef8__generated,
            0x0041_8ef8
        ),
        (
            oc781_fake_417828,
            OC781_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc781_fake_317d70,
            OC781_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc781_fake_317e30,
            OC781_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc781_fake_2b4a20,
            OC781_PREV_2B4A20,
            ee::s08::OVERRIDE_002B4A20,
            ee::s08::f_002b4a20__generated,
            0x002b_4a20
        ),
        (
            oc781_fake_2b21e0,
            OC781_PREV_2B21E0,
            ee::s08::OVERRIDE_002B21E0,
            ee::s08::f_002b21e0__generated,
            0x002b_21e0
        ),
        (
            oc781_fake_3b5910,
            OC781_PREV_3B5910,
            ee::s13::OVERRIDE_003B5910,
            ee::s13::f_003b5910__generated,
            0x003b_5910
        ),
        (
            oc781_fake_3e57f8,
            OC781_PREV_3E57F8,
            ee::s14::OVERRIDE_003E57F8,
            ee::s14::f_003e57f8__generated,
            0x003e_57f8
        ),
    );

    /// Common start of a fixture: scrambled registers, the fake hooks, the
    /// gate word and the game's gp.
    pub(crate) fn oc781_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc781_install();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC781_CTRL, OC781_MAGIC);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    /// `PATH_PlatInit` (`path_plat_init_2` in `bankmonitor.rs`): clears the 24 path
    /// records over random data, publishes the tables and callbacks and makes
    /// the two (faked) calls, one of which unwinds in some seeds.
    #[test]
    fn path_plat_init_matches() {
        covered(
            ee::s08::f_002ae048__generated,
            crate::game::sound::bankmonitor::path_plat_init_2,
            48,
            &|c, seed| {
                let mut r = oc781_machine(c, seed, 0x002a_e048, 2);
                for i in 0..24u32 {
                    c.bus.write32(0x004d_3e98 + 4 * i, r.next_u32());
                    for k in 0..10u32 {
                        c.bus.write32(0x004d_3ef8 + 0x28 * i + 4 * k, r.next_u32());
                    }
                }
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.pc = 0x002a_e048;
            },
        );
    }

    pub(crate) const SONGCREATE_P: u32 = DATA + 0x5000;

    pub(crate) const SONGCREATE_Q: u32 = DATA + 0x5400;

    pub(crate) const SONGCREATE_R: u32 = DATA + 0x6000;

    pub(crate) const SONGCREATE_V: u32 = DATA + 0x7000;

    /// `SongInstance_Create` (`song_instance_create_2` in `bankmonitor.rs`): allocation
    /// (fake) and the real `SongInstance_ctor` with random volume tables,
    /// section index, option words, a stack argument that is zero or not (the
    /// update call) and a fake unwinding in some call.
    #[test]
    fn song_instance_create_matches() {
        covered(
            ee::s08::f_002b1b98__generated,
            crate::game::sound::bankmonitor::song_instance_create_2,
            120,
            &|c, seed| {
                let mut r = oc781_machine(c, seed, 0x002b_1b98, 6);
                elf_image(c);
                c.bus.write32(OC781_CTRL, OC781_MAGIC);
                c.bus.write32(GAME_GP + 0x6fc, DATA + 0x8000);
                c.bus.write32(DATA + 0x8000, DATA + 0x8100);
                c.bus.write32(DATA + 0x8100, DATA + 0x8200);
                for off in (0..0x100u32).step_by(4) {
                    c.bus.write32(SONGCREATE_P + off, r.next_u32());
                }
                c.bus.write32(SONGCREATE_P + 0x88, r.next_u32() % 256);
                c.bus.write32(SONGCREATE_P + 0xa4, seed % 2);
                c.bus.write32(SONGCREATE_Q + 0x1c, r.next_u32() % 4);
                c.bus.write32(SONGCREATE_Q + 0x20, SONGCREATE_R);
                c.bus.write32(SONGCREATE_Q + 0x38, SONGCREATE_V);
                for i in 0..0x40u32 {
                    c.bus.write32(SONGCREATE_R + 4 * i, r.next_u32());
                }
                for i in 0..4u32 {
                    let v: u32 =
                        [0, 1, 126, 127, 128, 200, 0xffff_ffff, 50][(r.next_u32() % 8) as usize];
                    c.bus.write32(SONGCREATE_V + 4 * i, v);
                }
                c.g[A0][0] = sx(DATA + 0x9000);
                c.g[A1][0] = sx(DATA + 0x9100);
                c.g[A2][0] = sx(SONGCREATE_P);
                c.g[A3][0] = sx(SONGCREATE_Q);
                c.g[T0][0] = r.next_u32() as u64;
                c.g[T1][0] = r.next_u32() as u64;
                c.g[T2][0] = r.next_u32() as u64;
                c.g[T3][0] = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() as u64
                };
                c.pc = 0x002b_1b98;
            },
        );
    }

    macro_rules! oc859_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC859_CTRL) != OC859_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc859_fake_call(c, $addr, $idx);
                }
            )*
        };
    }

    oc859_fakes!();
}

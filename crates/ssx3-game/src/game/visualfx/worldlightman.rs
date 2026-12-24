//! `src/visualfx/worldlightman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Lights.

/// Point light fields read by `WorldLightMan_LightDistance`.
pub(crate) mod light {}

// ---------------------------------------------------------------------------
// Callees and field offsets.

pub(crate) mod callee {}

/// `WorldLightMan` fields.
pub(crate) mod lights {}

// ---------------------------------------------------------------------------
// Rider base state names.

// ---------------------------------------------------------------------------
// Rider cheat events.

// ---------------------------------------------------------------------------
// Handle tests.

/// `operator delete` (`__builtin_delete`, 0x317e50).
pub(crate) const DELETE: u32 = 0x0031_7e50;

// ---------------------------------------------------------------------------
// Deleting destructors.

/// The shared body of the tiny deleting destructors: republish the class's
/// vtable pointer at `off` in `this`, then `operator delete(this)` when bit 0
/// of the destructor flags (`a1`) is set. `ret` is the address the delete
/// returns to.
pub(crate) fn deleting_dtor(c: &mut Cpu, off: u32, vtable: u32, ret: u32) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[V0][0] = sx(vtable);
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A1][0] &= 1;
        let deleting = c.g[A1][0] != 0;
        let this = c.g[A0][0] as u32;
        let v = c.g[V0][0];
        Addr(this).off(off).sw(c, v);
        if deleting {
            c.cycles += 2;
            call_ptr(c, DELETE, ret)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Leaves: empty hooks.

// ---------------------------------------------------------------------------
// World light manager.

// ---------------------------------------------------------------------------
// `Avalanche_DestroyAll` (0x002d9b40).
//
// `void Avalanche::DestroyAll()`: free every avalanche's node list and clear
// the manager's tables.

pub(crate) mod cheat {}

pub(crate) mod cheat_rider {}

pub(crate) mod cheat_callee {}

pub(crate) mod attack_fx {}

// ---------------------------------------------------------------------------
// WorldLightMan_GetInstanceLighting (0x002f5400)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// WorldLightMan_GetOverlapRegion (0x2f5a70)

/// The overlap region table in the world light manager (`self+0x10`).
pub const WORLD_LIGHT_OVERLAP_REGIONS: u32 = 0x10;

/// Per-region stride of the overlap region table.
pub const WORLD_LIGHT_REGION_STRIDE: u32 = 0x40;

// ---------------------------------------------------------------------------
// WorldLightMan_AddPointLights (0x2f5af0)

// ---------------------------------------------------------------------------
// cPS2FogParticleMan_v02 (0x2dc190)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// RiderBase_DtorCheatCode (0x2f6388)

// ---------------------------------------------------------------------------
// The effect-object reset thunks (0x2f7ab8..0x2f7b90): tail calls to the
// `Reset` of each board effect, 7-cycle forwarding wrappers.

// ---------------------------------------------------------------------------
// VfxAvalanche_ctor (0x2f7c38)

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX::ResetThunk (0x2f7ea8)

// ---------------------------------------------------------------------------
// TransitionEffect_FadeCtor (0x2f8060): cFade_TObj::cFade_TObj(this, colour)

// ---------------------------------------------------------------------------
// cCutSceneTransitionMan dtor (0x2f81b8)

// ---------------------------------------------------------------------------
// Static constructor and destructor wrappers (0x2f8370 .. 0x2fae18)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ lights

    // ------------------------------------------------------------- leaves

    // ----------------------------------------------------------- world light

    // ---------------------------------------- RiderBase_UpdateCheatCode

    // -- slot 1/2: WorldLightMan_FindStrongestLights (0x2f5b68) --------------

    use crate::difftest::fakes;

    use crate::difftest;
    use crate::difftest::fresh;
    use std::sync::atomic::AtomicUsize;

    // ---- WScriptMan_LoadState -------------------------------------------

    pub(crate) const LS_ENTRY: u32 = 0x0030_bd20;

    pub(crate) const LS_SELF: u32 = DATA + 0x2000;

    pub(crate) const LS_STREAM: u32 = DATA + 0x6000;

    pub(crate) const LS_VTABLE: u32 = DATA + 0x7000;

    pub(crate) const LS_WORLD: u32 = DATA + 0x8000;

    pub(crate) const LS_TABLES: u32 = DATA + 0x4_0000;

    pub(crate) const LS_NODES: u32 = DATA + 0x5_0000;

    /// Gate for the fakes (in the machine's RAM): only the tests that write
    /// the magic word see them.
    pub(crate) const LS_CTRL: u32 = DATA + 0x2f_fff0;

    pub(crate) const LS_MAGIC: u32 = 0x5c21_9a10;

    /// What the stream's `read` hands out: the `count` word and the table id.
    pub(crate) const LS_COUNT_WORD: u32 = DATA + 0x2f_ffe0;

    pub(crate) const LS_ID_WORD: u32 = DATA + 0x2f_ffe4;

    /// Remaining nodes of each list, keyed by the list address.
    pub(crate) const LS_POPS: u32 = DATA + 0x30_0000;

    pub(crate) fn ls_pops(list: u32) -> u32 {
        LS_POPS + (list & 0xf_fffc)
    }

    /// The gated callee fake: logs like `fakes::fake_call`; `PopFront` hands out
    /// the list's remaining nodes (a counter in RAM), then 0.
    pub(crate) fn oc810_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        let pops = addr == 0x0030_b208;
        let n = if pops { c.bus.read32(ls_pops(a0)) } else { 0 };
        fakes::fake_call(c, addr);
        if pops && c.pc == ra {
            if n > 0 {
                c.bus.write32(ls_pops(a0), n - 1);
                c.g[V0][0] = (LS_NODES + 0x10 * n) as u64;
            } else {
                c.g[V0][0] = 0;
            }
        }
    }

    /// The stream's `read(buf, len)`: a 4-byte read to `sp` delivers the
    /// count, to `sp+4` the table id; anything else only logs.
    pub(crate) fn oc810_read_miss(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE && c.g[A2][0] as u32 == 4 {
            let dest = c.g[A1][0] as u32;
            let v = c.bus.read32(if dest & 4 == 0 {
                LS_COUNT_WORD
            } else {
                LS_ID_WORD
            });
            c.bus.write32(dest, v);
        }
        fakes::fake_call(c, target)
    }

    macro_rules! oc810_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(LS_CTRL) != LS_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc810_fake_call(c, $addr);
                }
            )*
            fn oc810_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc810_fakes!(
        (
            oc810_fake_pop_front,
            OC810_PREV_POP_FRONT,
            ee::s10::OVERRIDE_0030B208,
            ee::s10::f_0030b208__generated,
            0x0030_b208
        ),
        (
            oc810_fake_push_front,
            OC810_PREV_PUSH_FRONT,
            ee::s10::OVERRIDE_0030B260,
            ee::s10::f_0030b260__generated,
            0x0030_b260
        ),
        (
            oc810_fake_load_process_list,
            OC810_PREV_LOAD_PROCESS_LIST,
            ee::s10::OVERRIDE_0030BEE8,
            ee::s10::f_0030bee8__generated,
            0x0030_bee8
        ),
        (
            oc810_fake_collect_set_load,
            OC810_PREV_COLLECT_SET_LOAD,
            ee::s10::OVERRIDE_0030C700,
            ee::s10::f_0030c700__generated,
            0x0030_c700
        ),
        (
            oc810_fake_luno_clear,
            OC810_PREV_LUNO_CLEAR,
            ee::s05::OVERRIDE_00224F68,
            ee::s05::f_00224f68__generated,
            0x0022_4f68
        ),
        (
            oc810_fake_luno_read,
            OC810_PREV_LUNO_READ,
            ee::s05::OVERRIDE_002259A8,
            ee::s05::f_002259a8__generated,
            0x0022_59a8
        ),
        (
            oc810_fake_cache_get_data,
            OC810_PREV_CACHE_GET_DATA,
            ee::s13::OVERRIDE_003ACA38,
            ee::s13::f_003aca38__generated,
            0x003a_ca38
        ),
    );

    /// A script manager with a stream: `self->World`, the 50 global table
    /// pointers (some null), the lists' node counts, and the stream reads.
    pub(crate) fn ls_setup(c: &mut Cpu, seed: u32) {
        oc810_install_fakes();
        let mut r = fakes::machine(c, seed, 0x0810_5c21, 14);
        c.hooks.miss = oc810_read_miss;
        c.bus.write32(LS_CTRL, LS_MAGIC);
        difftest::fill(c, &mut r, LS_SELF, 0x100);
        c.bus.write32(LS_SELF + 0x28c, LS_WORLD);
        c.bus.write32(LS_WORLD + 4, DATA + 0x9000);
        for i in 0..50u32 {
            let t = if r.next_u32() % 3 == 0 {
                0
            } else {
                LS_TABLES + 0x10 * i
            };
            c.bus.write32(LS_SELF + 0x3cc + 4 * i, t);
        }
        c.bus.write32(ls_pops(LS_SELF + 0x2b8), seed % 3);
        c.bus.write32(ls_pops(LS_SELF + 0x2bc), (seed / 3) % 3);
        c.bus.write32(
            LS_COUNT_WORD,
            [0, 1, 2, 3, 0x8000_0000][(seed / 9 % 5) as usize],
        );
        c.bus.write32(LS_ID_WORD, r.next_u32() % 50);
        let vt = LS_VTABLE;
        c.bus
            .write16(vt + 0x10, (r.next_u32() as i16 as i32 & !3) as u16);
        c.bus.write32(vt + 0x14, fakes::FAKE);
        c.bus.write32(LS_STREAM, vt);
        c.g[A0][0] = LS_SELF as u64;
        c.g[A1][0] = LS_STREAM as u64;
        c.pc = LS_ENTRY;
    }

    /// The seeds reach the list loops and the counted loop: several distinct
    /// cycle totals, and some runs that return normally.
    #[test]
    fn wscript_man_load_state_paths() {
        let mut seen = std::collections::BTreeSet::new();
        let mut returned = 0;
        for seed in 0..180 {
            let mut c = fresh();
            ls_setup(&mut c, seed);
            let before = c.cycles;
            difftest::run_generated(&mut c, ee::s10::f_0030bd20__generated);
            seen.insert(c.cycles - before);
            returned += (c.pc == difftest::RA) as u32;
        }
        assert!(seen.len() >= 8, "paths {seen:?}");
        assert!(returned >= 20, "returned {returned}");
    }

    use crate::difftest::elf_image;

    use std::ptr::addr_of_mut;

    /// Gate of the oc1054 fakes (other tests' machines fall back to the real callees).
    pub(crate) const OC1054_GATE: u32 = crate::difftest::DATA + 0xf_0000;

    pub(crate) const OC1054_MAGIC: u32 = 0x1054_0c0e;

    macro_rules! oc1054_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1054_GATE) != OC1054_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc1054_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1054_fakes! {
        oc1054_fake_emitter_ctor, 0x0037_14b8, ee::s12::OVERRIDE_003714B8, ee::s12::f_003714b8__generated;
        oc1054_fake_holder_dtor, 0x002d_56b0, ee::s09::OVERRIDE_002D56B0, ee::s09::f_002d56b0__generated;
    }

    /// `a1 == 0xffff` (init when `a0 != 0`, destroy when `a0 == 0`) or another
    /// mode (early exit, every sixth seed); `calls`: the callee call index at
    /// which a fake may unwind.
    pub(crate) fn oc1054_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        oc1054_hook();
        let mut r = machine(c, seed, 0x1054, calls);
        elf_image(c);
        c.bus.write32(OC1054_GATE, OC1054_MAGIC);
        c.g[A0][0] = if seed % 2 == 0 {
            0
        } else {
            r.next_u32() as u64 | 1
        };
        c.g[A1][0] = if seed % 6 == 5 {
            r.next_u32() as u64
        } else {
            0xffff
        };
        r
    }

    /// The seeds reach the early exit, the destroy loop and the init path.
    #[test]
    fn visual_effects_man_static_init_destroy_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..12 {
            let mut c = crate::difftest::fresh();
            oc1054_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s09::f_002f6b88__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 3, "only {} distinct paths", seen.len());
    }

    // WorldLightMan_ctor: callees AllocOverlapList and the lighting query.
}

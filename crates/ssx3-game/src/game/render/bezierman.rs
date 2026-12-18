//! `src/render/bezierman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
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
// Callees and fixed addresses.

pub(crate) mod callee {

    // Cross-shard calls the generator emitted as `call_indirect`.

    pub const SND_LOCK: u32 = 0x003b_58a0;

    pub const SND_UNLOCK: u32 = 0x003b_58d8;

    pub const SND_STREAM_POSITION: u32 = 0x003b_6670;

    pub const SND_SUB_TIME: u32 = 0x003b_8ad8;

    pub const SND_SUB_STATUS: u32 = 0x003b_86c0;

    pub const SND_STREAM_INFO: u32 = 0x003b_7b48;

    pub const SND_SUB_STATE: u32 = 0x003b_7c40;

    pub const SND_STATUS: u32 = 0x003b_7f18;
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Register and memory helpers.

// ---------------------------------------------------------------------------
// PS2BezierMan_v21.

// ---------------------------------------------------------------------------
// PS2BezierMan_TestPatchBounds.

// ---------------------------------------------- PS2BezierMan_RenderPatchFX

// ------------------------------------------ PS2BezierMan_BuildPatchPacket

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    // PS2BezierMan_v21 -----------------------------------------------------

    // PS2BezierMan_TestPatchBounds ----------------------------------------

    use crate::difftest::fakes;

    use std::sync::atomic::AtomicUsize;

    /// Gate word of the allocator fake (in each machine's own RAM).
    pub(crate) const OC795_CTRL: u32 = DATA + 0x20_0010;

    pub(crate) const OC795_MAGIC: u32 = 0x0795_f4c3;

    pub(crate) static OC795_PREV_ALLOC: AtomicUsize = AtomicUsize::new(0);

    /// Gated fake of the allocator (`0x317d70`): logs the call like
    /// `fakes::fake_call`, may unwind, returns a pointer into the data area.
    pub(crate) fn oc795_fake_alloc(c: &mut Cpu) {
        if c.bus.read32(OC795_CTRL) != OC795_MAGIC {
            return fakes::fall_back(c, &OC795_PREV_ALLOC, ee::s10::f_00317d70__generated);
        }
        fakes::fake_call(c, 0x0031_7d70);
    }

    pub(crate) fn oc795_hook() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc795_fake_alloc,
            &OC795_PREV_ALLOC,
        );
    }

    use std::ptr::addr_of_mut;

    // ------------------------------------------------ PS2BezierMan_EmitPatchType1

    // ---------- PS2BezierMan_DebugDrawGrid ----------

    use crate::difftest::elf_image;

    /// Gate word of this module's fakes, and the steering bits (own address and
    /// magic in the machine's RAM: other tests' machines run the real bodies).
    pub(crate) const OC1467_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1467_MAGIC: u32 = 0x1467_f00d;

    pub(crate) const OC1467_STEER: u32 = OC1467_CTRL + 4;

    /// Fixture: the graphics manager, the display state stack, the bezier
    /// manager, the object the view matrix comes from, patch records, the
    /// packet cursor, and the deferred manager.
    pub(crate) const OC1467_GM: u32 = DATA + 0x5_0000;

    pub(crate) const OC1467_STATE: u32 = DATA + 0x5_8000;

    pub(crate) const OC1467_BM: u32 = DATA + 0x5_9000;

    pub(crate) const OC1467_OBJ: u32 = DATA + 0x5_f000;

    pub(crate) const OC1467_PTRS: u32 = DATA + 0x5_f400;

    pub(crate) const OC1467_CURSOR: u32 = DATA + 0x5_f800;

    pub(crate) const OC1467_PACKETS: u32 = DATA + 0x5_fa00;

    pub(crate) const OC1467_DM: u32 = DATA + 0x20_1000;

    macro_rules! oc1467_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1467_CTRL) != OC1467_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                    oc1467_after(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            fn oc1467_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    /// The bucket finder answers "none" for some steering bits.
    pub(crate) fn oc1467_after(c: &mut Cpu, target: u32) {
        // The generated body clears the deferred count (bm+0x5364) first: the
        // emitters (faked) are what fill it, so a steered fake does so here.
        if matches!(target, 0x0038_ca70 | 0x0038_ce20) {
            let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
            let s = c.bus.read32(OC1467_STEER) >> ((n + 5) % 28);
            if s & 1 != 0 {
                c.bus.write32(OC1467_BM + 0x5364, 1 + (s >> 1) % 3);
            }
        }
        if target == 0x0039_5000 {
            let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
            if c.bus.read32(OC1467_STEER) >> (n % 32) & 1 != 0 {
                c.g[V0][0] = 0;
            }
        }
    }

    oc1467_fakes! {
        oc1467_fake_0031be50, 0x0031_be50, ee::s10::OVERRIDE_0031BE50, ee::s10::f_0031be50__generated;
        oc1467_fake_00374a88, 0x0037_4a88, ee::s12::OVERRIDE_00374A88, ee::s12::f_00374a88__generated;
        oc1467_fake_00374ae0, 0x0037_4ae0, ee::s12::OVERRIDE_00374AE0, ee::s12::f_00374ae0__generated;
        oc1467_fake_00374b38, 0x0037_4b38, ee::s12::OVERRIDE_00374B38, ee::s12::f_00374b38__generated;
        oc1467_fake_00394ed0, 0x0039_4ed0, ee::s13::OVERRIDE_00394ED0, ee::s13::f_00394ed0__generated;
        oc1467_fake_003747a0, 0x0037_47a0, ee::s12::OVERRIDE_003747A0, ee::s12::f_003747a0__generated;
        oc1467_fake_0038c788, 0x0038_c788, ee::s12::OVERRIDE_0038C788, ee::s12::f_0038c788__generated;
        oc1467_fake_0038ca70, 0x0038_ca70, ee::s12::OVERRIDE_0038CA70, ee::s12::f_0038ca70__generated;
        oc1467_fake_0038ce20, 0x0038_ce20, ee::s12::OVERRIDE_0038CE20, ee::s12::f_0038ce20__generated;
        oc1467_fake_00395000, 0x0039_5000, ee::s13::OVERRIDE_00395000, ee::s13::f_00395000__generated;
        oc1467_fake_00364240, 0x0036_4240, ee::s12::OVERRIDE_00364240, ee::s12::f_00364240__generated;
        oc1467_fake_00362978, 0x0036_2978, ee::s12::OVERRIDE_00362978, ee::s12::f_00362978__generated;
        oc1467_fake_0038d968, 0x0038_d968, ee::s12::OVERRIDE_0038D968, ee::s12::f_0038d968__generated;
        oc1467_fake_0037d968, 0x0037_d968, ee::s12::OVERRIDE_0037D968, ee::s12::f_0037d968__generated;
    }

    /// The terrain end-of-pass fixture: hooked fakes, the game image, the
    /// managers, and queues of 0..3 patches (counts and records random).
    pub(crate) fn oc1467_setup(c: &mut Cpu, seed: u32) {
        oc1467_hook();
        let mut r = fakes::machine(c, seed, 0x1467, 16);
        elf_image(c);
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        w(c, OC1467_CTRL, OC1467_MAGIC);
        w(c, OC1467_STEER, r.next_u32());
        w(c, GAME_GP + 0x2a90, OC1467_GM);
        w(c, OC1467_GM + 0xe84, OC1467_STATE);
        w(c, OC1467_GM + 0x18f0, OC1467_DM);
        w(c, OC1467_GM + 0x6b90, r.next_u32() & 1);
        w(c, OC1467_GM + 0x274, r.next_u32() & 1);
        w(c, OC1467_GM + 0x10d8, OC1467_OBJ);
        w(c, OC1467_GM + 0x5a00, OC1467_CURSOR);
        w(c, OC1467_OBJ + 0x118, 0x100);
        w(c, OC1467_OBJ + 0x11c, fakes::FAKE);
        w(c, OC1467_CURSOR, OC1467_PACKETS);
        crate::difftest::fill(c, &mut r, OC1467_STATE - 0x20, 12);
        crate::difftest::fill(c, &mut r, OC1467_PTRS, 0x100);
        crate::difftest::fill(c, &mut r, OC1467_DM + 0x5_0000 + 0x7490, 0x20);
        crate::difftest::fill(c, &mut r, OC1467_DM + 0x6_0000 + 0x7ca0, 0x10);
        for q in [0x458, 0x3c9c, 0x4a60, 0x4d84, 0x5364] {
            let n = r.next_u32() % 5;
            w(c, OC1467_BM + q, n.wrapping_sub(1));
            let step = if q == 0x4d84 { 0x14 } else { 0x10 };
            let first = if q == 0x5364 { 0x5368 } else { q + 4 };
            for i in 0..4u32 {
                let e = OC1467_BM + first + step * i;
                // Word 0 of the deferred records takes few values so that
                // neighbours sometimes match.
                let w0 = if q == 0x5364 {
                    0x0003_0000 | (r.next_u32() % 3)
                } else {
                    OC1467_PTRS + (r.next_u32() & 0x3f0)
                };
                w(c, e, w0);
                w(c, e + 4, r.next_u32() & 0x3);
                w(c, e + 8, r.next_u32());
                w(
                    c,
                    e + 0xc,
                    if q == 0x5364 {
                        OC1467_PTRS + (r.next_u32() & 0x3f0)
                    } else {
                        r.next_u32()
                    },
                );
            }
        }
        // The deferred records' state word 0 starts the dedupe key.
        c.g[A0][0] = sx(OC1467_BM);
        c.pc = 0x0038_b370;
    }

    /// The seeds take many distinct paths.
    #[test]
    fn ps2_bezier_man_v18_paths() {
        use crate::difftest::{fresh, run_generated};
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = fresh();
            oc1467_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s12::f_0038b370__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 12, "only {} distinct paths", totals.len());
    }

    // ----------------------------------------------------------- patch fx
}

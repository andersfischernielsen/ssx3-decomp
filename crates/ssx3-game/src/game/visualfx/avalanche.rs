//! `src/visualfx/avalanche.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Avalanche node events.

// ---------------------------------------------------------------------------
// Avalanche active-node array.

// ---------------------------------------------------------------------------
// Avalanche.

/// `Avalanche` fields used by the update.
mod av {}

/// Direct callees of the avalanche update.
mod av_callee {}

// ---------------------------------------------------------------------------
// `Avalanche_GetObjectMatrix` (0x2d9c00): find the avalanche node whose object
// id matches, copy its rotation matrix, scale it and store its position in
// the output matrix.

// ---------------------------------------------------------------------------
// `Avalanche_FreeHistories` (0x002d9a80).
//
// `void Avalanche::FreeHistories()`: stop every avalanche that has a history
// and release the history links.

pub(crate) mod avalanche {}

// --------------------------------------------------- VfxAvalanche_Render

pub(crate) mod avg {}

// ---------------------------------------------------------------------------
// Avalanche_RenderActive (0x2d8ea8)

// Avalanche node (`self`) fields.
/// `self->frame`: the history frame the node was last advanced to.
#[cfg(test)]
pub(crate) const AVSH_FRAME: u32 = 0x0;

/// `self->pos` (t4Vector): the accumulated position.
#[cfg(test)]
pub(crate) const AVSH_POS: u32 = 0x10;

/// `self->mat` (4x4): the accumulated orientation.
#[cfg(test)]
pub(crate) const AVSH_MAT: u32 = 0x20;

/// `self->fB4`: the fade fraction `Avalanche_ComputeInstanceFade` writes.
#[cfg(test)]
pub(crate) const AVSH_FADE: u32 = 0xb4;

/// `self->data`: the packed history (see `AVSH_D_*`).
#[cfg(test)]
pub(crate) const AVSH_DATA: u32 = 0x2e0;

/// `self->emitting`: emit particles while replaying.
#[cfg(test)]
pub(crate) const AVSH_EMITTING: u32 = 0x2ec;

// Packed history (`self->data`) fields.
/// Start position (t4Vector) the history is reset to.
#[cfg(test)]
pub(crate) const AVSH_D_START: u32 = 0xe0;

/// Pointer to the 10-byte frame records.
#[cfg(test)]
pub(crate) const AVSH_D_FRAMES: u32 = 0xfc;

/// Frame count, as a float.
#[cfg(test)]
pub(crate) const AVSH_D_LENGTH: u32 = 0x100;

/// Playback rate multiplier, as a float.
#[cfg(test)]
pub(crate) const AVSH_D_RATE: u32 = 0x10c;

// ---------------------------------------------------------------------------
// `Avalanche_UpdateInstance` (0x2d7ca8): advance one active avalanche node by
// `t` (scaled by the data block's rate), sample its history, and either copy
// the frame into the node and emit particles, or end the node. Returns in V0
// whether the node is still alive.

// ---------------------------------------------------------------------------
// `Avalanche_Stop` (0x2d81b0): free the spawn buffer, release every live
// instance, stop the avalanche sound and count the danger manager's active
// avalanches down.

// ---------------------------------------------------------------------------
// `Avalanche_ExportHistoryFiles` (0x2d8258): write the three history files.

// ---------------------------------------------------------------------------
// `Avalanche_WriteData` (0x2d82a0): write `rows` rows of `stride` bytes. A
// direct write goes out as it is; otherwise each row is reversed into a
// buffer first. Returns `stride * rows`.

// ---------------------------------------------------------------------------
// `Avalanche_LoadHistoryFile` (0x2d87d0): open the history file of the
// current location, read its header, and load the history when the magic
// matches; then apply the loaded history.

// ---------------------------------------------------------------------------
// Avalanche_Start (0x2d97a8) and Avalanche_LoadState (0x2d9d68)

// ---------------------------------------------------------------------------
// `Avalanche_UpdateInstance` (0x2d7ca8): advance one active avalanche node by
// `t` (scaled by the data block's rate), sample its history, and either copy
// the frame into the node and emit particles, or end the node. Returns in V0
// whether the node is still alive.

// ---------------------------------------------------------------------------
// `Avalanche_WriteData` (0x2d82a0).

// ---------------------------------------------------------------------------
// `Avalanche_GetProximityInfo` (0x2da1c0).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::elf_image;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::machine;

    use crate::difftest::fill;
    use crate::difftest::put_vec;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use ssx3_ee_rt::Cpu;

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of this test's fake in the machine's RAM.
    pub(crate) const OC1041_CTRL: u32 = DATA + 0x21_0040;

    pub(crate) const OC1041_MAGIC: u32 = 0x0c10_4141;

    pub(crate) const OC1041_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1041_OUT: u32 = DATA + 0x2000;

    pub(crate) const OC1041_DATA: u32 = DATA + 0x3000;

    pub(crate) const OC1041_FRAMES: u32 = DATA + 0x4000;

    pub(crate) static OC1041_PREV_SPAWN_AT: AtomicUsize = AtomicUsize::new(0);

    /// `DynamicEmitter_SpawnAt` stand-in: logs every register the caller set
    /// up and returns (or unwinds), unless the gate word is off.
    pub(crate) fn oc1041_fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(OC1041_CTRL) != OC1041_MAGIC {
            return fakes::fall_back(c, &OC1041_PREV_SPAWN_AT, ee::s12::f_003717c0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0037_17c0, ra);
    }

    /// A packed history of 3..8 frames, a node at some frame and a sample
    /// time that is the same frame, frame 0, a step back, a step forward or
    /// past the end; emitting or not; zero and non-zero rotation axes.
    pub(crate) fn oc1041_setup(c: &mut Cpu, seed: u32) -> Events {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003717C0),
            oc1041_fake_spawn_at,
            &OC1041_PREV_SPAWN_AT,
        );
        let mut r = machine(c, seed, 0x2d5778, 4);
        elf_image(c);
        c.bus.write32(OC1041_CTRL, OC1041_MAGIC);
        // cAvalanche_m_UpdateTimeStep = 1/60, PatchColourScale2 = 1.
        c.bus.write32(GAME_GP.wrapping_add(0x974), 0x3c88_8889);
        c.bus.write32(GAME_GP.wrapping_add(0x9b8), 0x3f80_0000);

        let len = 3 + seed % 6;
        let len_f = if seed % 5 == 4 {
            len as f32 + 0.5
        } else {
            len as f32
        };
        // The history.
        c.bus.write32(OC1041_DATA + AVSH_D_LENGTH, len_f.to_bits());
        let life = match seed % 4 {
            0 => 1000.0f32,
            1 => 0.1,
            2 => len as f32,
            _ => f32::from_bits(r.f32(20.0)).abs(),
        };
        c.bus.write32(OC1041_DATA + 0x104, life.to_bits());
        let flat = r.f32(2.0);
        c.bus.write32(OC1041_DATA + 0x108, flat);
        let mode = if seed % 3 == 0 {
            2
        } else {
            (r.next_u32() & 0xffff) as u16
        };
        c.bus.write16(OC1041_DATA + 0xf0, mode);
        let rate = match seed % 5 {
            3 => 4.0f32,
            1 => 0.25,
            _ => 1.0,
        };
        c.bus.write32(OC1041_DATA + AVSH_D_RATE, rate.to_bits());
        put_vec(
            c,
            OC1041_DATA + AVSH_D_START,
            [r.f32(5.0), r.f32(5.0), r.f32(5.0), r.f32(5.0)],
        );
        c.bus.write32(OC1041_DATA + AVSH_D_FRAMES, OC1041_FRAMES);
        fill(c, &mut r, OC1041_FRAMES, 0x40);
        // Frame records are 10 bytes: vel 0..2, colour 3..5, axis 6..8, angle 9.
        for i in 0..len + 3 {
            let rec = OC1041_FRAMES + 10 * i;
            if seed % 4 == 0 || (seed % 7 == 0 && i % 2 == 0) {
                for k in 6..9 {
                    c.bus.write8(rec + k, 0);
                }
            } else if r.next_u32() % 5 == 0 {
                c.bus.write8(rec + 6, 0x40);
            }
        }

        // The node.
        let target = (seed / 2) % (len + 2);
        // The frame the function samples (clamped to the last pair).
        let target_eff = if target + 1 >= len { len - 2 } else { target };
        let frame_now = match (seed / 3) % 5 {
            0 => target_eff,
            1 => 0,
            2 => target_eff + 1,
            3 => target_eff.saturating_sub(1),
            _ => r.next_u32() % (len + 1),
        };
        c.bus.write32(OC1041_SELF + AVSH_FRAME, frame_now);
        c.bus
            .write32(OC1041_SELF + AVSH_EMITTING, (seed % 3 != 1) as u32);
        put_vec(
            c,
            OC1041_SELF + AVSH_POS,
            [r.f32(9.0), r.f32(9.0), r.f32(9.0), r.f32(9.0)],
        );
        for i in 0..16 {
            c.bus.write32(OC1041_SELF + AVSH_MAT + 4 * i, r.f32(4.0));
        }
        c.bus.write32(OC1041_SELF + AVSH_FADE, r.f32(1.0));
        c.bus.write32(OC1041_SELF + AVSH_DATA, OC1041_DATA);
        for i in 0..4 {
            c.bus.write32(OC1041_OUT + 4 * i, 0xdead_0000 + i);
        }

        let frac = [0.0f32, 0.25, 0.75][(seed % 3) as usize];
        c.g[A0][0] = OC1041_OUT as u64;
        c.g[A1][0] = OC1041_SELF as u64;
        let mode = schedule(c, &mut r, seed, 0x002d_5778);
        c.f[12] = ((target as f32 + frac) / 30.0).to_bits();
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    /// The fixture reaches the reset, the replay and the emit paths.
    #[test]
    fn avalanche_sample_history_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = fresh();
            oc1041_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s09::f_002d5778__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 12, "only {} distinct paths", totals.len());
    }

    /// Gate word of this module's fakes (own address and magic in the
    /// machine's RAM: other tests' machines run the real bodies), then the
    /// word of random bits that steers the faked collision answers.
    pub(crate) const OC1042_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1042_MAGIC: u32 = 0x1042_f00d;

    pub(crate) const OC1042_STEER: u32 = OC1042_CTRL + 4;

    /// Fixture objects, clear of the fake log (`DATA+0x100000`) and of the
    /// pointers the fakes return (`DATA..DATA+0x40000`).
    pub(crate) const OC1042_NODE: u32 = DATA + 0x5_0000;

    pub(crate) const OC1042_SRC: u32 = DATA + 0x5_1000;

    pub(crate) const OC1042_TRI: u32 = DATA + 0x5_2000;

    pub(crate) const OC1042_TBL: u32 = DATA + 0x5_3000;

    pub(crate) const OC1042_BASE: u32 = DATA + 0x5_3100;

    pub(crate) const OC1042_AV: u32 = DATA + 0x5_4000;

    pub(crate) const OC1042_OBJ: u32 = DATA + 0x5_6000;

    pub(crate) const OC1042_WORLD: u32 = DATA + 0x5_7000;

    pub(crate) const OC1042_WORLD2: u32 = DATA + 0x5_7100;

    pub(crate) const OC1042_CTX: u32 = DATA + 0x5_7200;

    /// Every faked callee: a gated fake in its override slot that logs the
    /// call (all registers) and returns a pointer; `oc1042_after` then
    /// steers the collision answers.
    macro_rules! oc1042_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1042_CTRL) != OC1042_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                    oc1042_after(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            fn oc1042_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    /// Bit `k` of the steering word, rotated by the call index.
    pub(crate) fn oc1042_bit(c: &mut Cpu, k: u32) -> bool {
        let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
        c.bus.read32(OC1042_STEER) >> ((n * 7 + k) % 32) & 1 != 0
    }

    /// The faked answers: the first sweep test (`Nash_FindClosestObjectContact`)
    /// finds a contact or not, the second (`0x336850`) returns a signed
    /// distance, `0x350698` accepts the object or not.
    pub(crate) fn oc1042_after(c: &mut Cpu, target: u32) {
        match target {
            0x0033_78c0 => {
                if !oc1042_bit(c, 0) {
                    c.g[V0][0] = 0;
                }
            }
            0x0033_6850 => {
                c.f[0] = if oc1042_bit(c, 1) {
                    1.5f32.to_bits()
                } else {
                    (-1.0f32).to_bits()
                };
            }
            0x0035_0698 => c.g[V0][0] = oc1042_bit(c, 2) as u64,
            _ => {}
        }
    }

    oc1042_fakes! {
        oc1042_fake_00317e30, 0x0031_7e30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated;
        oc1042_fake_003177f0, 0x0031_77f0, ee::s10::OVERRIDE_003177F0, ee::s10::f_003177f0__generated;
        oc1042_fake_0032fb48, 0x0032_fb48, ee::s11::OVERRIDE_0032FB48, ee::s11::f_0032fb48__generated;
        oc1042_fake_003378c0, 0x0033_78c0, ee::s11::OVERRIDE_003378C0, ee::s11::f_003378c0__generated;
        oc1042_fake_00350698, 0x0035_0698, ee::s11::OVERRIDE_00350698, ee::s11::f_00350698__generated;
        oc1042_fake_00336850, 0x0033_6850, ee::s11::OVERRIDE_00336850, ee::s11::f_00336850__generated;
        oc1042_fake_00418ef8, 0x0041_8ef8, ee::s15::OVERRIDE_00418EF8, ee::s15::f_00418ef8__generated;
        oc1042_fake_00416210, 0x0041_6210, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated;
        oc1042_fake_002d64d8, 0x002d_64d8, ee::s09::OVERRIDE_002D64D8, ee::s09::f_002d64d8__generated;
        oc1042_fake_002d9738, 0x002d_9738, ee::s09::OVERRIDE_002D9738, ee::s09::f_002d9738__generated;
        oc1042_fake_002edb20, 0x002e_db20, ee::s09::OVERRIDE_002EDB20, ee::s09::f_002edb20__generated;
        oc1042_fake_002d55c0, 0x002d_55c0, ee::s09::OVERRIDE_002D55C0, ee::s09::f_002d55c0__generated;
        oc1042_fake_002d5658, 0x002d_5658, ee::s09::OVERRIDE_002D5658, ee::s09::f_002d5658__generated;
        oc1042_fake_002d5598, 0x002d_5598, ee::s09::OVERRIDE_002D5598, ee::s09::f_002d5598__generated;
    }

    /// Hooked fakes, the game image (constants, `D_004FF120` vectors), the
    /// node and the avalanche table, a random hit record on the stack.
    /// `calls`: the call index at which a fake may unwind.
    pub(crate) fn oc1042_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        oc1042_hook();
        let mut r = fakes::machine(c, seed, 0x1042, calls);
        elf_image(c);
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        w(c, OC1042_CTRL, OC1042_MAGIC);
        w(c, OC1042_STEER, r.next_u32());
        // World -> +0x84 -> +0x20: the collision context.
        w(c, GAME_GP.wrapping_sub(0x848), OC1042_WORLD);
        w(c, OC1042_WORLD + 0x84, OC1042_WORLD2);
        w(c, OC1042_WORLD2 + 0x20, OC1042_CTX);
        // Sub-steps per frame and the "bounce on contact" flag.
        w(c, GAME_GP + 0x9d8, 1 + seed % 3);
        w(c, GAME_GP + 0x9dc, (seed / 3) % 2);
        // The node: source (a vec4 at +0x40), length, fade, radius, type.
        for i in 0..4 {
            w(c, OC1042_SRC + 0x40 + 4 * i, r.f32(500.0));
        }
        w(c, OC1042_NODE + 0xf0, (seed / 2) % 2);
        w(c, OC1042_NODE + 0xf8, OC1042_SRC);
        let length = [1.0f32, 3.0, 4.0, 2.5, 5.0][(seed % 5) as usize];
        let fade = [1.0f32, 2.0, 3.0][((seed / 5) % 3) as usize];
        let radius = [100.0f32, 30.0, 400.0, 200.0][((seed / 7) % 4) as usize];
        w(c, OC1042_NODE + 0x100, length.to_bits());
        w(c, OC1042_NODE + 0x108, fade.to_bits());
        w(c, OC1042_NODE + 0x110, radius.to_bits());
        // The avalanche table: object count (< 32 or full), event count, rows.
        let count = [0u32, 1, 3, 31, 32][((seed / 4) % 5) as usize];
        c.bus.write16(OC1042_AV + 0xc, count as u16);
        c.bus.write16(
            OC1042_AV + 0xe,
            [0u16, 5, 63, 64][((seed / 9) % 4) as usize],
        );
        let obj = if seed % 6 == 0 {
            0
        } else {
            OC1042_OBJ + 0x40 * (seed % 3)
        };
        for k in 0..count.min(32) {
            // Row k holds the hit object when `seed / 3` is even and k == 0.
            let o = if k == 0 && (seed / 3) % 2 == 0 {
                obj
            } else {
                OC1042_OBJ + 0x400 + 4 * k
            };
            w(c, OC1042_AV + 0x10 + 8 * k, r.next_u32());
            w(c, OC1042_AV + 0x14 + 8 * k, o);
        }
        // The surface test of the hit triangle: a table entry of kind 6 and
        // a record of kind 3 (some seeds fail one of them).
        w(c, GAME_GP + 0x16c8, OC1042_TBL);
        w(c, OC1042_TBL, OC1042_BASE);
        let tri_ok = seed % 4 != 1;
        c.bus.write8(OC1042_TRI + 0x155, 1);
        c.bus
            .write16(OC1042_TRI + 0x156, if seed % 7 == 3 { 0xffff } else { 2 });
        w(c, OC1042_BASE + 8 + 0x24, if seed % 5 == 2 { 4 } else { 6 });
        w(
            c,
            OC1042_BASE + 0x30 + 0x3f0,
            if seed % 3 == 2 { 1 } else { 3 },
        );
        // The stack frame below the call: a random hit record (palette of
        // zero, -1, small floats and random bits), then the pieces the
        // faked callees would have filled.
        let sp0 = (c.g[SP][0] as u32).wrapping_sub(0x3e0);
        for i in 0..0xf8u32 {
            let v = match r.next_u32() % 12 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 1.0f32.to_bits(),
                4 => (-1.0f32).to_bits(),
                5 => 0.5f32.to_bits(),
                6 => r.f32(2.0),
                7 => r.f32(300.0),
                _ => r.next_u32(),
            };
            w(c, sp0 + 4 * i, v);
        }
        w(c, sp0 + 0xf0, obj);
        w(c, sp0 + 0xf4, if tri_ok { OC1042_TRI } else { 0 });
        c.g[A0][0] = sx(OC1042_NODE);
        c.g[A1][0] = sx(OC1042_AV);
        r
    }

    /// The seeds make many different paths (distinct cycle totals).
    #[test]
    fn avalanche_bake_node_history_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1042_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s09::f_002d66a0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 40, "only {} distinct paths", seen.len());
    }

    // ----------------------------------------------------------------------
    // Avalanche_WriteHistoryFile.

    // 0x3debf0 opensync: success flag in v0, the handle through a3.

    // 0x2d82a0 writeData: returns the bytes it wrote (size * count).

    // Fixture objects live in DATA+0x1000.. (clear of the fake log at
    // DATA+0x100000 and of the allocator regions); this module's fakes are
    // gated by one word in the machine's RAM.

    macro_rules! oc1075_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1075_CTRL) != OC1075_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1075_fake_call(c);
                }
            )*
        };
    }

    oc1075_fakes!();
}

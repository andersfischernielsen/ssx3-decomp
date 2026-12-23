//! `src/visualfx/lensfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use crate::abi::r32;

pub(crate) use crate::game::render::particle::at;

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// World streamer.

/// Streamer view records: 0x50 bytes each at `wc + 0x250`.
pub(crate) mod view {}

// ---------------------------------------------------------------- world painter

// ---------------------------------------------------------------------------
// World painter views.

// ---------------------------------------------------------------------------
// IrradianceRef_Resolve.

// ---------------------------------------------------------------------------
// Bolt-on FX.

// ---------------------------------------------------------------------------
// World painter getters.

// ---------------------------------------------------------------------------
// World painter view colours.

// ---------------------------------------------------------------------------
// WorldPainter / lens effects.

// ---------------------------------------------------------------------------
// Bolt-on effects.

// ---------------------------------------------------------------------------
// Lens FX emitters.

// ---------------------------------------------------------------------------
// Helpers.

pub(crate) mod world_painter {}

// ---------------------------------------------------------------------------
// WorldPainter_ComputeColourFactor (0x2edf00).

// ---------------------------------------------------------------------------
// IrradianceRef_GetEntry (0x2ee010)

pub(crate) mod painter {}

// ---------------------------------------------------------------------------
// World painter getters (lensfx.cpp / renderstateman.cpp).

// ------------------------------- WorldPainter_GetLightGlow18 / GetWeather58

// ---------------------------------------------------------------------------
// WorldPainter_GetLightGlow10 (0x2eedf8), WorldPainter_GetWeather40 (0x2ee6a8)

// ---------------------------------------------------------------------------
// WorldPainter_GetLightGlow08 (0x2eedb0), WorldPainter_GetWeather50 (0x2ee660)

// ---------------------------------------------------------------------------
// 0x2ee978 WorldPainter_GetWeather98, 0x2ee5b8 WorldPainter_GetWeather38

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    // --------------------------------------------------------------- bolt-on FX

    // -----------------------------------------------------------------------
    // 0x2ee6f0 WorldPainter_GetWeather30.

    // ------------------------------------------------------------- FX / emitters

    // ------------------------------------------------------------------
    // Bolt-on effects.

    // ------------------------------------------------------- world painter

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// The painter view table entry `view`: its sun holder -> object ->
    /// vtable whose slots `slots` are fakes (FAKE + 0x10 i).
    pub(crate) fn painter_sun(
        c: &mut Cpu,
        r: &mut Rng,
        view: u32,
        holder: u32,
        vt: u32,
        slots: &[u32],
    ) {
        let entry = 0x004f_a370u32.wrapping_add(view.wrapping_mul(0xf0));
        let obj = holder + 0x40;
        c.bus.write32(entry + 0x14, holder);
        c.bus.write32(holder, obj);
        c.bus.write32(obj + 4, vt);
        for (i, &off) in slots.iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 % 64) & !3;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
        }
    }

    // (fakes imported above)

    // ------------------------------------------------------- world painter

    use std::sync::atomic::AtomicUsize;

    use std::ptr::addr_of_mut;

    /// The fakes' gate word and the fixture's option bits, in the machine's RAM.
    pub(crate) const OC1472_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1472_MAGIC: u32 = 0x1e45_f1c4;

    /// `self` (the packets at +0x64a0, the Z pixels at +0x6510), the parameter
    /// block, the output float.
    pub(crate) const OC1472_SELF: u32 = DATA + 0x4000;

    pub(crate) const OC1472_PARAMS: u32 = DATA + 0x300;

    pub(crate) const OC1472_OUT: u32 = DATA + 0x200;

    /// The renderer object behind the global at `0x4a5b80`, and the table of
    /// 0xa4-byte render targets its `+0x59cc` points at.
    pub(crate) const OC1472_RENDERER: u32 = DATA + 0x8_0000;

    pub(crate) const OC1472_TARGETS: u32 = DATA + 0x9_0000;

    pub(crate) const OC1472_VIF1_FIFO: u32 = 0x1000_5000;

    /// Option bits (a random 5-bit word per seed).
    pub(crate) const OPT_VIF1_BUSY: u32 = 1;

    pub(crate) const OPT_GIF_BUSY: u32 = 2;

    pub(crate) const OPT_FIFO_BUSY: u32 = 4;

    pub(crate) const OPT_FINISH_EARLY: u32 = 8;

    pub(crate) const OPT_FIFO_BUSY_AFTER_DMA: u32 = 16;

    pub(crate) static OC1472_PREV_SYNC_PATH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1472_PREV_SEND_GIF: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1472_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1472_CTRL) == OC1472_MAGIC
    }

    /// Make a VIF1 FIFO that stays busy (a `DIRECT` code short of its data).
    pub(crate) fn oc1472_fifo_busy(c: &mut Cpu) {
        let direct = 0x5000_0002u128 | 0x11u128 << 32 | 0x22u128 << 64 | 0x33u128 << 96;
        c.bus.write128(OC1472_VIF1_FIFO, direct);
        c.next_event = c.next_event.min(c.cycles + 30);
    }

    /// `sceGsSyncPath` for this fixture: a logged fake.
    pub(crate) fn oc1472_fake_sync_path(c: &mut Cpu) {
        if !oc1472_gated(c) {
            return fakes::fall_back(c, &OC1472_PREV_SYNC_PATH, ee::s15::f_003fdb18__generated);
        }
        let ra = r32(c, RA);
        fakes::fake(c, 0x003f_db18, ra);
    }

    /// `Dma_SendGifNormal` for this fixture: a logged fake. After the first
    /// packet the GS FINISH event arrives at once or only at a later event;
    /// after the second one the VIF1 FIFO may stay busy.
    pub(crate) fn oc1472_fake_send_gif(c: &mut Cpu) {
        if !oc1472_gated(c) {
            return fakes::fall_back(c, &OC1472_PREV_SEND_GIF, ee::s12::f_00371940__generated);
        }
        let ra = r32(c, RA);
        fakes::fake(c, 0x0037_1940, ra);
        if c.pc != ra {
            return;
        }
        let options = c.bus.read32(OC1472_CTRL + 4);
        if ra == 0x002e_c6e8 {
            if options & OPT_FINISH_EARLY != 0 {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .hw
                    .gs
                    .raise_event(2);
            } else {
                c.next_event = c.next_event.min(c.cycles + 30);
            }
        } else if ra == 0x002e_c738 && options & OPT_FIFO_BUSY_AFTER_DMA != 0 {
            oc1472_fifo_busy(c);
        }
    }

    /// The fixture's event hook: ends every busy state (CHCR.STR of VIF1 and
    /// GIF, the VIF1 FIFO by a VIF1 reset), raises GS FINISH, and re-arms the
    /// next event 20 cycles away so no wait can spin for long. Keeps the test
    /// machines' runaway budget.
    pub(crate) fn oc1472_event(c: &mut Cpu) -> bool {
        use ssx3_ps2::hw::ch;
        assert!(
            c.cycles < crate::difftest::cycle_budget(),
            "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
            c.cycles,
            c.pc
        );
        {
            let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
            for n in [ch::VIF1, ch::GIF] {
                hw.ch[n].chcr &= !0x100u32;
            }
            if hw.vif1.pending_words() > 0 {
                hw.vif1.write_reg(0x10, 1);
            }
            hw.gs.raise_event(2);
        }
        c.next_event = c.cycles + 20;
        false
    }

    pub(crate) fn oc1472_hook() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FDB18),
            oc1472_fake_sync_path,
            &OC1472_PREV_SYNC_PATH,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00371940),
            oc1472_fake_send_gif,
            &OC1472_PREV_SEND_GIF,
        );
    }

    /// A fixture: a Z buffer of `bw` x `bh` random 24-bit pixels, a rectangle
    /// that is inside it (every third seed: the "all pixels counted" path) or
    /// random and partly outside, random Z threshold, a render target and
    /// the hardware busy states of the option word.
    pub(crate) fn oc1472_setup(c: &mut Cpu, seed: u32) {
        oc1472_hook();
        let mut r: Rng = machine(c, seed, 0x2e_c478, 5);
        c.hooks.event = oc1472_event;
        c.bus.write32(OC1472_CTRL, OC1472_MAGIC);
        let options = r.next_u32() & 0x1f;
        c.bus.write32(OC1472_CTRL + 4, options);

        c.bus.write32(0x004a_5b80, OC1472_RENDERER);
        c.bus.write32(OC1472_RENDERER + 0x59c8, r.next_u32() % 3);
        c.bus.write32(OC1472_RENDERER + 0x59cc, OC1472_TARGETS);
        c.bus
            .write32(OC1472_RENDERER + 0x5a80, r.next_u32() % 0x400);
        fill(c, &mut r, OC1472_TARGETS, 0x80);

        let inside = seed % 3 == 0;
        let (x0, y0, rw, rh, xo, yo, bw, bh);
        if inside {
            x0 = (r.next_u32() % 3) as f32;
            y0 = (r.next_u32() % 3) as f32;
            rw = (1 + r.next_u32() % 4) as f32;
            rh = (1 + r.next_u32() % 4) as f32;
            xo = 0.0;
            yo = 0.0;
            bw = (x0 + rw) as u32 + r.next_u32() % 3;
            bh = (y0 + rh) as u32 + r.next_u32() % 3;
        } else {
            let frac = |r: &mut Rng| if r.next_u32() % 4 == 0 { 0.5 } else { 0.0 };
            x0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
            y0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
            rw = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
            rh = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
            xo = (r.next_u32() % 4) as f32 + frac(&mut r);
            yo = (r.next_u32() % 4) as f32 + frac(&mut r);
            bw = if r.next_u32() % 10 == 0 {
                0
            } else {
                1 + r.next_u32() % 7
            };
            bh = r.next_u32() % 7;
        }
        let threshold = (r.next_u32() & 0x00ff_ffff) as f32;
        let params = [x0, y0, rw, rh, xo, yo, bw as f32, bh as f32, 0.0, threshold];
        for (i, v) in params.into_iter().enumerate() {
            c.bus.write32(OC1472_PARAMS + 4 * i as u32, v.to_bits());
        }
        fill(c, &mut r, OC1472_SELF + 0x6510, 0x40);

        {
            use ssx3_ps2::hw::ch;
            let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
            if options & OPT_VIF1_BUSY != 0 {
                hw.ch[ch::VIF1].chcr |= 0x100;
            }
            if options & OPT_GIF_BUSY != 0 {
                hw.ch[ch::GIF].chcr |= 0x100;
            }
        }
        if options & (OPT_VIF1_BUSY | OPT_GIF_BUSY) != 0 {
            c.next_event = c.next_event.min(30);
        }
        if options & OPT_FIFO_BUSY != 0 {
            oc1472_fifo_busy(c);
        }
        c.g[A0][0] = sx(OC1472_SELF);
        c.g[A1][0] = sx(OC1472_PARAMS);
        c.g[A2][0] = sx(OC1472_OUT);
    }

    /// The seeds reach many different paths of the generated body (the cycle
    /// totals differ per pixel count, branch and wait).
    #[test]
    fn lens_fx_v04_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        let mut outs = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1472_setup(&mut c, seed);
            let before = c.cycles;
            ee::s09::f_002ec478__generated(&mut c);
            if c.pc == crate::difftest::RA {
                seen.insert(c.cycles - before);
                outs.insert(c.bus.read32(OC1472_OUT));
            }
        }
        assert!(
            seen.len() >= 25,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
        assert!(outs.len() >= 8, "only {} distinct results", outs.len());
    }
}

//! `src/lib/snd.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Fields of the driver state block.
pub(crate) mod state {}

/// Fields of the second global block.
pub(crate) mod sync {}

/// `SndChannel` (0x8c bytes).
pub(crate) mod chan {}

/// Addresses of `SND_UtkDecodeExcitation`.
pub(crate) mod exc {}

// ---------------------------------------------------------------------------
// Sound driver globals.

// ---------------------------------------------------------------------------
// Register arithmetic as the compiled code does it.

pub(crate) mod utk {}

// ---------------------------------------------------------------------------
// SND_DecUtk_DecodeLoop (0x3c9520, EA SND library)

pub(crate) mod pan {}

pub(crate) mod release {

    // State fields.

    // Channel fields (0x8c bytes each).

    // Voice status block fields.

    // Status table entries.
}

// ---------------------------------------------------------------------------
// SND_EeMix (0x3c8968)

// ---------------------------------------------------------------------------
// SNDSTRM_HandleChunk (0x3b7080).

// ---------------------------------------------------------------------------
// SND_ChannelApplyLowpass (0x3c3178)

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// SNDSTRM_SetPan (0x3b7f60)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Callees.

#[allow(dead_code)]
pub(crate) const SND_STATE: u32 = 0x0050_a8e8;

/// Addresses and offsets of `SND_SifDmaUpload` (0x3c4788).
#[allow(dead_code)]
pub(crate) const SND_DMA_STATE: u32 = 0x0050_ad00;
#[allow(dead_code)]
pub(crate) const SND_DMA_QUEUED: u32 = 0x0cc0;

#[cfg(test)]
pub(crate) mod tests {
    use ssx3_ee as ee;
    crate::difftest::events::driven!(oc238_gen_prebuffering, ee::s13::f_003b70f8__generated);
    use super::*;

    use crate::difftest::Rng;

    use ssx3_ee_rt::Cpu;

    crate::difftest::events::driven!(gen_set_volume, ee::s13::f_003b85f0__generated);

    use crate::difftest::events::driven;

    driven!(psh_gen_driven, ee::s13::f_003bb820__generated);

    driven!(fade_gen_driven, ee::s13::f_003b8530__generated);

    crate::difftest::events::driven!(sndstrm_start_channel_gen, ee::s13::f_003c6760__generated);

    // -- shared fake callees (WScriptMan_TryRunKillScript, MeshAnim_Randomize
    //    Nodes, SpeechSystem_StreamWaitCallback) ---------------------------
    //
    // These three tests fake callees that other units' tests call too, and the
    // suite runs its tests in parallel, so a fake acts only in a machine that
    // carries `FAKE_MAGIC` at `FAKE_CTRL` in its own RAM; every other machine
    // (and the other side of the diff) gets the body the fake replaced.

    // -- WScriptMan_TryRunKillScript fake callees -------------------------
    //
    // `HasKillScript` is faked (logging through `difftest::fakes::fake` so the
    // argument dance is compared) to pick the "no script" and "run it" paths;
    // the world's script lookup is faked to "not found" (-1, which a forced
    // fake result cannot express) so `RunKillScript` takes its short path.

    // -- MeshAnim_RandomizeNodes fake callee ------------------------------
    //
    // The RNG (`Rand_NextMain`) is faked, logging every register at each of
    // the five calls per node so the caller's argument dance is compared.

    driven!(oc325_gen_free_slot, ee::s14::f_003d7c38__generated);

    // ------------------------------------------------------------ SNDSTRM

    driven!(oc337_gen_find_by_channel, ee::s14::f_003ce378__generated);

    driven!(oc337_gen_sub_index, ee::s14::f_003ce118__generated);

    //@FAKES@

    crate::difftest::events::driven!(oc692_gen_brp, ee::s13::f_003b6788__generated);

    crate::difftest::events::driven!(oc692_gen_smv, ee::s13::f_003b8160__generated);

    crate::difftest::events::driven!(oc692_gen_ipt, ee::s13::f_003bc0b0__generated);

    crate::difftest::events::driven!(oc692_gen_seed, ee::s13::f_003bc588__generated);

    crate::difftest::events::driven!(oc692_gen_acfg, ee::s13::f_003c0e28__generated);

    crate::difftest::events::driven!(oc692_gen_iic, ee::s13::f_003c1638__generated);

    macro_rules! oc695_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC695_CTRL) != OC695_MAGIC {
                        return fakes::fall_back(c, &$prev, ee::$shard::$gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
        };
    }

    oc695_fakes! {}

    driven!(oc696_gen_mix_scaled, ee::s14::f_003cbb78__generated);

    crate::difftest::events::driven!(oc1132_gen_set_lowpass, ee::s13::f_003b8978__generated);

    // ---- gated callee fakes (own gate word and mailboxes in machine RAM) --

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }

    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced, through the chain in `prev`).
    macro_rules! oc1585_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1585_CTRL) != OC1585_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
        };
    }

    oc1585_fakes! {}
}

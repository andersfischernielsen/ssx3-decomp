//! `src/mem/memstd.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::lw as lw_3;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::p_8 as p_5;
pub(crate) use crate::game::fe::fereal::gp;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    use super::ee;
    use super::Callee;

    /// `Serialize_ReadU32_2` (`0x002d2558`).
    pub(crate) const SERIALIZE_READ_U32_2: Callee = Callee {
        addr: 0x002d_2558,
        f: ee::s09::Serialize_ReadU32_2,
    };

    /// `Serialize_ReadU8` (`0x002d2790`).
    pub(crate) const SERIALIZE_READ_U8: Callee = Callee {
        addr: 0x002d_2790,
        f: ee::s09::Serialize_ReadU8,
    };

    /// `MD5_Update` (`0x0031d3a8`).
    pub(crate) const MD5_UPDATE: Callee = Callee {
        addr: 0x0031_d3a8,
        f: ee::s10::MD5_Update,
    };

    /// `MD5_Transform` (`0x0031c350`).
    pub(crate) const MD5_TRANSFORM: Callee = Callee {
        addr: 0x0031_c350,
        f: ee::s10::MD5_Transform,
    };

    /// `DLHeap_MoreCore` (`0x0031ffd8`).
    pub(crate) const DLHEAP_MORE_CORE: Callee = Callee {
        addr: 0x0031_ffd8,
        f: ee::s10::DLHeap_MoreCore,
    };

    /// `VidEnginePlayer_StartPlayback` (`0x002536c8`).
    pub(crate) const VIDENGINEPLAYER_START_PLAYBACK: Callee = Callee {
        addr: 0x0025_36c8,
        f: ee::s06::VidEnginePlayer_StartPlayback,
    };

    /// `PS2_SONY_CODEC_INTERNAL_FreeFrame` (`0x003b08e0`).
    pub(crate) const SONY_CODEC_FREE_FRAME: Callee = Callee {
        addr: 0x003b_08e0,
        f: ee::s13::f_003b08e0,
    };

    /// `MD5_HashString64` (`0x00317690`).
    pub(crate) const MD5_HASH_STRING64: Callee = Callee {
        addr: 0x0031_7690,
        f: ee::s10::f_00317690,
    };

    /// `MD5_HashString` (`0x00317710`).
    pub(crate) const MD5_HASH_STRING: Callee = Callee {
        addr: 0x0031_7710,
        f: ee::s10::f_00317710,
    };

    /// `DLHeap_IAlloc` (`0x0031f858`).
    pub(crate) const DLHEAP_IALLOC: Callee = Callee {
        addr: 0x0031_f858,
        f: ee::s10::f_0031f858,
    };

    pub(crate) const C_BUILTIN_DELETE: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::__builtin_delete,
    };
}

// ---------------------------------------------------------------------------
// Video engine.

// ---------------------------------------------------------------------------
// Networking (d-elf comm system).

// ---------------------------------------------------------------------------
// Memory manager.

// ---------------------------------------------------------------------------
// Video, lobby and setup managers.

// ---------------------------------------------------------------------------
// Video / buddies / login.

// ---------------------------------------------------------------------------
// Debug printf and movie/audio helpers.

// ---------------------------------------------------------------------------
// Small list / object helpers.

/// `MEM_ValidateBlock(block)` (0x2522b0): validate an allocated block's
/// magic (`BS`, `BF`, `BM`), its flag word and (for `BM`) the end marker,
/// recording the error code in `gp - 0x27c` and returning 1 when valid.
pub fn mem_validate_block(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        let _block = abi::arg(c, 0);
        frame.save(c, 16, 0x10);
        c.g[V0][0] = 0x4253;
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        c.g[V1][0] = c.lhu(c.g[S0][0] as u32);
        let t = c.g[V1][0] != c.g[V0][0];
        c.g[T0][0] = 0;
        // 0: done without the error store, 1: error code in V0, 2: error
        // code written to gp - 0x27c
        let mut state = 0u32;
        if !t {
            c.cycles += 4;
            c.g[V0][0] = c.lhu(p_5(c.g[S0][0] as u32, 2));
            c.g[V0][0] &= 0x8000;
            if c.g[V0][0] != 0 {
                c.g[T0][0] = 1;
                state = 1;
            } else {
                c.cycles += 2;
                c.g[V0][0] = 2;
                state = 2;
            }
        }
        if state == 0 {
            // not `BS`: `BF` (free) and `BM` (mixed) blocks
            c.cycles += 3;
            c.g[V0][0] = 0x4246;
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[V0][0] = 0x424d;
            let mut direct = false;
            if !t {
                c.cycles += 4;
                c.g[V0][0] = c.lhu(p_5(c.g[S0][0] as u32, 2));
                c.g[V0][0] &= 0x4000;
                if c.g[V0][0] == 0 {
                    direct = true;
                } else {
                    c.cycles += 5;
                    c.g[A0][0] = lw_3(c, p_5(c.g[S0][0] as u32, 0x10));
                    call_ptr(c, 0x0025_2248, 0x0025_230c)?;
                    c.g[T0][0] = c.g[V0][0];
                    if c.g[T0][0] == 0 {
                        direct = true;
                    } else {
                        c.cycles += 4;
                        c.g[A0][0] = lw_3(c, p_5(c.g[S0][0] as u32, 0x14));
                        call_ptr(c, 0x0025_2248, 0x0025_2320)?;
                        c.g[T0][0] = c.g[V0][0];
                        state = 1;
                    }
                }
            } else {
                c.cycles += 2;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = 4;
                if t {
                    state = 2;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu(p_5(c.g[S0][0] as u32, 2));
                    c.g[V0][0] &= 0x2000;
                    let t = c.g[V0][0] == 0;
                    c.g[A2][0] = 0x4245_0000;
                    if t {
                        c.cycles += 2;
                        c.g[T0][0] = 1;
                        state = 1;
                    } else {
                        c.cycles += 16;
                        c.g[V1][0] = lw_3(c, p_5(c.g[S0][0] as u32, 4));
                        c.g[A2][0] |= 0x4e44;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                        c.g[A0][0] = c.lbu(p_5(c.g[V1][0] as u32, 1));
                        c.g[A1][0] = c.lbu(p_5(c.g[V1][0] as u32, 2));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                        c.g[A0][0] = sx((c.g[A0][0] as u32) << 16);
                        c.g[A3][0] = c.lbu(p_5(c.g[V1][0] as u32, 3));
                        c.g[V0][0] |= c.g[A0][0];
                        c.g[A1][0] = sx((c.g[A1][0] as u32) << 8);
                        c.g[V0][0] |= c.g[A1][0];
                        c.g[V0][0] |= c.g[A3][0];
                        let t = c.g[V0][0] != c.g[A2][0];
                        c.g[V0][0] = 3;
                        if t {
                            state = 2;
                        } else {
                            c.cycles += 2;
                            c.g[T0][0] = 1;
                            state = 1;
                        }
                    }
                }
            }
            if direct {
                state = 3;
            }
        }
        if state == 2 {
            c.cycles += 1;
            c.sw(gp(c, -0x27c), c.g[V0][0]);
        }
        if state != 3 {
            c.cycles += 1;
        }
        c.cycles += 4;
        c.g[V0][0] = c.g[T0][0];
        frame.restore_ra(c, 0);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // -------------------------------------------------------------- memory

    // ------------------------------------------------------------------
    // Video / buddies / login.

    // -------------------------------------------------- debug and movie

    // ----------------------------------------------------------- video player

    // ---------- VD_TextureSink (ctor, DrawFrame) ----------

    driven!(vdts_ctor_gen, ee::s06::f_00254410__generated);

    /// The `miss` hook with a fixed 4-cycle cost.
    pub(crate) fn norm_miss(c: &mut Cpu, target: u32) {
        let before = c.cycles;
        crate::difftest::fakes::fake_call(c, target);
        c.cycles = before + 4;
    }

    driven!(upl_gen, ee::s06::f_00254c48__generated);

    use crate::difftest::events::driven;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;

    pub(crate) fn gated(c: &mut Cpu, gate: u32, magic: u32) -> bool {
        c.bus.read32(gate) == magic
    }

    driven!(recv_generated, ee::s06::f_00256730__generated);

    /// Fake-control block for this module's DirtySock fakes.
    pub(crate) const LIFECYCLE_FAKE_BASE: u32 = DATA + 0x6_0000;

    pub(crate) const LIFECYCLE_DESTROY_GATE: u32 = LIFECYCLE_FAKE_BASE;

    pub(crate) const LIFECYCLE_UTILDESTROY_GATE: u32 = LIFECYCLE_FAKE_BASE + 4;

    pub(crate) const LIFECYCLE_COMPLETE_GATE: u32 = LIFECYCLE_FAKE_BASE + 8;

    pub(crate) const LIFECYCLE_COMPLETE_RESULT: u32 = LIFECYCLE_FAKE_BASE + 12;

    pub(crate) const LIFECYCLE_LINKCREATE_GATE: u32 = LIFECYCLE_FAKE_BASE + 16;

    pub(crate) const LIFECYCLE_LINKCREATE_RESULT: u32 = LIFECYCLE_FAKE_BASE + 20;

    pub(crate) const LIFECYCLE_DELETE_GATE: u32 = LIFECYCLE_FAKE_BASE + 24;

    pub(crate) const LIFECYCLE_FAKE_MAGIC: u32 = 0x5eed_0003;

    /// `__builtin_delete`: fixed-cost stand-in (the real allocator walk
    /// needs a heap block the fixture does not build).
    pub(crate) fn lifecycle_delete_fake(c: &mut Cpu) {
        if !gated(c, LIFECYCLE_DELETE_GATE, LIFECYCLE_FAKE_MAGIC) {
            return fall_back(
                c,
                prev_cell(lifecycle_delete_fake),
                ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `NetGameLinkDestroy`: result unused; fixed cost.
    pub(crate) fn lifecycle_destroy_fake(c: &mut Cpu) {
        if !gated(c, LIFECYCLE_DESTROY_GATE, LIFECYCLE_FAKE_MAGIC) {
            return fall_back(
                c,
                prev_cell(lifecycle_destroy_fake),
                ee::s14::f_003e67f8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `NetGameUtilDestroy`: result unused; fixed cost.
    pub(crate) fn lifecycle_utildestroy_fake(c: &mut Cpu) {
        if !gated(c, LIFECYCLE_UTILDESTROY_GATE, LIFECYCLE_FAKE_MAGIC) {
            return fall_back(
                c,
                prev_cell(lifecycle_utildestroy_fake),
                ee::s14::f_003e6e70__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `NetGameUtilComplete`: pending-connect poll; forced completion.
    pub(crate) fn lifecycle_complete_fake(c: &mut Cpu) {
        if !gated(c, LIFECYCLE_COMPLETE_GATE, LIFECYCLE_FAKE_MAGIC) {
            return fall_back(
                c,
                prev_cell(lifecycle_complete_fake),
                ee::s14::f_003e6fc8__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(LIFECYCLE_COMPLETE_RESULT) as u64;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `NetGameLinkCreate`: link creation; forced handle.
    pub(crate) fn lifecycle_linkcreate_fake(c: &mut Cpu) {
        if !gated(c, LIFECYCLE_LINKCREATE_GATE, LIFECYCLE_FAKE_MAGIC) {
            return fall_back(
                c,
                prev_cell(lifecycle_linkcreate_fake),
                ee::s14::f_003e66f0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(LIFECYCLE_LINKCREATE_RESULT) as u64;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn install_lifecycle_fakes() {
        hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003E67F8),
            lifecycle_destroy_fake,
            prev_cell(lifecycle_destroy_fake),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003E6E70),
            lifecycle_utildestroy_fake,
            prev_cell(lifecycle_utildestroy_fake),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003E6FC8),
            lifecycle_complete_fake,
            prev_cell(lifecycle_complete_fake),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003E66F0),
            lifecycle_linkcreate_fake,
            prev_cell(lifecycle_linkcreate_fake),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            lifecycle_delete_fake,
            prev_cell(lifecycle_delete_fake),
        );
    }
}

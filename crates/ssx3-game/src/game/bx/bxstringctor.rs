//! `src/bx/bxstringctor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;

use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x0026_a378, path_read_event, "Path_ReadEvent")];

// ---------------------------------------------------------------------------
// Callees, under the names the generated bodies give them.

pub(crate) mod callee {

    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::sound::bankmonitor::callee::PATH_DATA_READ_INT;

    pub const EA_MEM_ALLOC_NAMED: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::EA_MemAllocNamed,
    };

    pub const MULTIPARTICLE_MAN_CLEAR: Callee = Callee {
        addr: 0x0035_7b38,
        f: ee::s11::f_00357b38,
    };

    pub const MULTIPARTICLE_CTOR: Callee = Callee {
        addr: 0x0035_7e80,
        f: ee::s11::f_00357e80,
    };

    pub const CHUNK_RESOLVE_RELOCATE_DMA: Callee = Callee {
        addr: 0x003a_c358,
        f: ee::s13::f_003ac358,
    };

    pub const PATH_DATA_READ_FLOAT_3: Callee = Callee {
        addr: 0x0026_ba88,
        f: ee::s07::f_0026ba88,
    };

    pub const SUPERPIPE_COMPUTE_DESIRED_EYE: Callee = Callee {
        addr: 0x0017_85f0,
        f: ee::s02::f_001785f0,
    };

    pub const SUPERPIPE_COMPUTE_LOOK_AT: Callee = Callee {
        addr: 0x0017_8758,
        f: ee::s02::f_00178758,
    };

    pub const CHASE_CAMERA_RESET_FOR_RIDER: Callee = Callee {
        addr: 0x0016_6c60,
        f: ee::s02::f_00166c60,
    };

    pub const CHASE_CAMERA_INIT_FROM_RIDER: Callee = Callee {
        addr: 0x0016_6550,
        f: ee::s02::f_00166550,
    };
}

pub(crate) mod path {}

pub(crate) mod cursor {}

pub(crate) mod addr {

    /// `operator delete`.
    pub const MEM_MAN_FREE: u32 = 0x0031_7e50;

    /// `cMemMan_free`.
    pub const MEM_MAN_FREE_NOSIZE: u32 = 0x0031_7e98;
}

/// The inlined 4-component dot product: `lqc2 vf3, a; lqc2 vf5, b;
/// vaddw.x vf6, vf0, vf0w (1); vmul vf4, vf3, vf5; vaddy.x/vmaddz.x/
/// vmaddw.x` (x + y + z + w into vf4.x); `qmfc2 rt, vf4`. Returns the dot
/// (x lane) bits as left in `rt`.
#[inline(always)]
pub(crate) fn vdot4(c: &mut Cpu, a: u32, b: u32, rt: usize) -> FpuF32 {
    c.lqc2(3, a);
    c.lqc2(5, b);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.qmfc2(rt, 4);
    FpuF32(c.g[rt][0] as u32)
}

// ---------------------------------------------------------------------------
// Path_QueryEvents.

// ---------------------------------------------------------------------------
// Path_GetPointAtDistance.

// ---------------------------------------------------------------------------
// Path events.

// ---------------------------------------------------------------------------
// Copies of a field, conditional on the arguments.

// ---------------------------------------------------------------------------
// LobbyMan_On*_Thunk.

// ---------------------------------------------------------------------------
// Message-map thunks.

// ---------------------------------------------------------------------------
// Path data, playback and the replay snapshot list.

// ---------------------------------------------------------------------------
// Path readers.

// ---------------------------------------------------------------------------
// Path events.

// ---------------------------------------------------------------------------
// cBXString, cChallenger.

// ---------------------------------------------------------------------------
// `cSetupMan_ClientRecvMsg11` (0x269b90): store the message id in the caller's
// word, allocate a 12-byte message node, fill kind/vtable/extra, allocate and
// link a list node, and splice it in after the head stored at `gp-0xc8`+0xf0.
// The 0xFD/0xFE constructors differ only in those constants and the extra
// word (`cSetupMan_ClientRecvMsg10/12/13` are the same shape).

// ---------------------------------------------------------------------------
// `Path_ReadEvent` (0x26a378): read an event key, look it up in the fixed
// 21-entry key table into `dst`, then read the event's delta and two floats.
pub fn path_read_event(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        c.g[A0][0] = c.g[SP][0];
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0x10);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
        callee::PATH_DATA_READ_INT.call(c, 0x0026_a39c)?;
        c.sw(c.g[S1][0] as u32, 0u64);
        c.g[V0][0] = 0x440000;
        c.g[A2][0] = c.g[V0][0];
        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x53d0));
        let first_differs = c.g[V1][0] != c.g[A0][0];
        c.g[A1][0] = 0u64;
        if !first_differs {
            c.cycles += 2;
        } else {
            c.cycles += 1;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
            loop {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A1][0] as i64) < 21i64) as u64;
                let out_of_range = c.g[V0][0] == 0;
                c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x53d0));
                if out_of_range {
                    break;
                }
                c.cycles += 6;
                c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                if c.g[V1][0] != c.g[A0][0] {
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    if event_due(c) {
                        deliver_event_here(c, 0x0026_a3c4);
                    }
                    continue;
                }
                c.cycles += 1;
                c.sw(c.g[S1][0] as u32, c.g[A1][0]);
                break;
            }
            c.cycles += 1;
        }
        c.g[A1][0] = c.g[S0][0];
        c.cycles += 14;
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
        callee::PATH_DATA_READ_INT.call(c, 0x0026_a3f8)?;
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = c.g[S0][0];
        callee::PATH_DATA_READ_FLOAT_3.call(c, 0x0026_a408)?;
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xc));
        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
        callee::PATH_DATA_READ_FLOAT_3.call(c, 0x0026_a414)?;
        c.lq(16, frame.at(c, 0x30));
        c.lq(17, frame.at(c, 0x20));
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cSetupMan message handlers.

// ---------------------------------------------------------------------------
// Setup-manager message helpers.

// ---------------------------------------------------------------------------
// Path_FindMarkerBoundary (0x00269f18).

// ---------------------------------------------------------------------------
// Path_GetClosestPoint (0x26a428)

// ---------------------------------------------------------------------------
// PathData_FindNearTrackPaths (0x0026b178)

// ---------------------------------------------------------------------------
// PathData_FindNearAIPaths.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as SENTINEL;

    pub(crate) use crate::game::render::particle::tests::gp_at;

    use ssx3_ee as ee;

    // Path_QueryEvents -----------------------------------------------------

    // Path_GetPointAtDistance ---------------------------------------------

    // ------------------------------------------------------------------- paths

    /// The lazily built BELibrary singleton (`gp - 0x1f04`): a zeroed dummy so
    /// the file/allocator paths fail fast instead of waiting on the disc.
    pub(crate) fn be_library(c: &mut Cpu) {
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    }

    // ------------------------------------------------------------------
    // Path readers.

    // ------------------------------------------------------------------
    // Path events.

    // ------------------------------------------------------- challenger/string

    // ------------------------------------------------------------ path/search

    pub(crate) const W_2: u32 = DATA + 0x5_0000;

    pub(crate) const RM: u32 = DATA + 0x5_1000;

    pub(crate) const RIDERS: u32 = DATA + 0x5_2000;

    pub(crate) const BE_2: u32 = DATA + 0x5_3000;

    pub(crate) const DB: u32 = DATA + 0x5_4000;

    pub(crate) const VTS: u32 = DATA + 0x5_5000;

    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    pub(crate) fn run(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = SENTINEL as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, SENTINEL, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// A dummy world (`gp-0x848`), its player/bolt manager, the script DB and
    /// the BELibrary singleton (`gp-0x1f04`).
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(gp_at(-0x1f04), BE_2);
        c.bus.write32(gp_at(-0x848), W_2);
        c.bus.write32(W_2 + 0x7c, RM);
        c.bus.write32(W_2 + 0x84, RM);
        c.bus.write32(RM + 0x84, RIDERS);
        c.bus.write32(RIDERS + 0x10, 0);
        c.bus.write32(W_2 + 0x8c, DB);
        c.bus.write32(DB + 4, VTS);
        r
    }

    /// [`base_3`] plus the size-class pool allocator and a dlmalloc arena.
    pub(crate) fn alloc_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = base_3(c, seed, salt);
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot_2, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let block_base = nodes;
            for n in 0..16u32 {
                let node = block_base + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, block_base);
            c.bus.write32(GAME_GP + slot_2, pool);
            nodes += block * 16;
        }
        run(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        r
    }

    /// A `{delta = 0, fn = fake}` vtable pair at `off` in `vt`.
    pub(crate) fn slot_2(c: &mut Cpu, vt: u32, off: u32, index: u32) {
        c.bus.write16(vt + off, 0);
        c.bus.write32(vt + off + 4, FAKE + 0x10 * index);
    }

    #[test]
    fn path_read_event_matches() {
        check(
            ee::s07::f_0026a378__generated,
            path_read_event,
            80,
            &|c, seed| {
                let mut r = base_3(c, seed, 0x26a3);
                let src = DATA + 0x1000;
                let dst = DATA + 0x2000;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(src);
                c.g[A2][0] = sx(dst);
                c.bus.write32(src + 4, (seed % 25) as u32);
                for i in 0..21u32 {
                    c.bus.write32(0x0044_53d0 + 4 * i, i * 3);
                }
                fill(c, &mut r, dst, 0x20);
                fill(c, &mut r, src + 8, 0x10);
            },
        );
    }

    // ------------------------------------------------------ cSetupMan queue

    // be_library is defined in this module

    // ------------------------------------------------------------ Path_Read.

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC804_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC804_MAGIC: u32 = 0x4f43_3834;

    pub(crate) const OC804_SELF: u32 = DATA + 0x21_0000;

    pub(crate) const OC804_WORLD: u32 = DATA + 0x25_0000;

    /// Scrambled registers, fake hooks, the fakes' gate, stack junk below `sp`
    /// (half of its words 0), the world at `gp-0x848`.
    pub(crate) fn oc804_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC804_CTRL, OC804_MAGIC);
        for i in 1..=0x300u32 {
            let w = if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32()
            };
            c.bus.write32(crate::difftest::SP - 4 * i, w);
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC804_WORLD);
        r
    }

    // ------------------------------------------------------------------
    // `NetEventFD_dtor` (0x269da0), `NetEventFE_dtor` (0x269e20).
    // (`LobbyMan_GlobalCtors` lives in `dirtysock/tagsunk.rs`.)

    use ssx3_ee_rt::cpu::sx;

    // Plain fakes: log the call, return the forced result or a hash.

    // Mailbox fakes: the call is logged, then `v0` is the mailbox word at
    // `CTRL + 0x10 + 4k`, sign-extended (a zero or negative result, which the call log
    // cannot force).
}

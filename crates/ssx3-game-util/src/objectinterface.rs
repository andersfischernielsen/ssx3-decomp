//! `src/util/objectinterface.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-objectinterface-1`): the world accessors, the occlusion test, the stats manager
//! (`SSXStatsMan`: its constructor, its static tables) and the halo sprite drawer.
//!
//! The world, the render context and their drawers stay in guest RAM where the register-level
//! code reads them: the world singleton behind `gp - 0x848` (instance manager at `+0x84`, whose
//! occlusion manager is at `+0x8c`), the world drawer behind `gp - 0x854`, and the render
//! context behind `gp + 0x2a90` (packet cursor `+0xe84`, texture words `+0xf50`, drawer vtable
//! `+0x10d8`), all through named offsets.
//!
//! Calls into code that is still register-level stay `gcall`/`gvcall`s by address (the
//! allocator, the stats manager's constructor, the drawer's methods behind the vtables,
//! `Avalanche_GetObjectMatrix`, and the static initialiser called by the global constructor
//! stub), so the call logs match the old bodies'. The occlusion test asks `vu0lib` for the answer
//! of the VU0 routine the game ran.
//!
//! Floats: the halo's rotation angle goes through [`FpuF32`] in the old operation order
//! (`spin * k`, `-spin * k`, `c.eq.s` against zero) and reaches the drawer in `f12`; `f12` and
//! `f13` hold the size and the spin at the calls that take no float argument, as they did.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the occlusion loop, stack
//! frames, the scratch registers the old bodies left behind, and the copy of the previous packet
//! that `HaloModifier_DrawQuad` wrote only to overwrite it with the GS state template (the same
//! 0x14 bytes). The static initialiser is the old body's 432 stores as a table (see [`INIT_OPS`]).

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameModule, OcclusionMan};
use ssx3_game_base::scratch::lend;
use ssx3_vu::vu::vu0lib::PlaneSet;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Avalanche_GetObjectMatrix(a0, a1)`.
const AVALANCHE_GET_OBJECT_MATRIX: u32 = 0x002d_9c00;

// --- Guest data. -------------------------------------------------------------------------------

/// The game's `gp`.
const GP_ADDR: u32 = 0x004a_30f0;
/// `gp - 0x848`: the world singleton; its instance manager (`+0x84`); that one's instances
/// block (`+0x88`) and occlusion manager (`+0x8c`).
const WORLD_PTR: u32 = GP_ADDR - 0x848;
const WORLD_INSTANCES_MAN: u32 = 0x84;
#[cfg(test)]
const MAN_INSTANCES: u32 = 0x88;
#[cfg(test)]
const MAN_OCCLUSION: u32 = 0x8c;
/// The occlusion manager: the number of active curtains (`+0x10c`), the candidate mask (`+0x110`)
/// and the curtain pointers (`+0x8`, 8 bytes apart).
#[cfg(test)]
const OCC_COUNT: u32 = 0x10c;
#[cfg(test)]
const OCC_MASK: u32 = 0x110;
#[cfg(test)]
const OCC_INSTANCES: u32 = 0x8;
/// A curtain's own plane and its four side planes.
const CURTAIN_PLANES: u32 = 0x50;
/// `gp + 0x910`: the stats manager singleton.
const STATS_MAN_PTR: u32 = GP_ADDR + 0x910;
/// The allocation size and tag of the stats manager (`"SSXStatsMan"`).
const STATS_MAN_SIZE: u32 = 1;
const STATS_MAN_TAG: u32 = 0x0048_6758;

/// `gp - 0x854`: the world drawer object; the render context behind `gp + 0x2a90`.
const WORLD_DRAWER_PTR: u32 = GP_ADDR - 0x854;
const RENDER_CTX_PTR: u32 = GP_ADDR + 0x2a90;
/// The render context: the GS packet cursor, the drawer's vtable pointer, the texture words.
const CTX_PACKET: u32 = 0xe84;
const CTX_DRAWER: u32 = 0x10d8;
const CTX_TEXTURES: u32 = 0xf50;
/// The visibility test, the sprite and rotated-sprite methods: slots of the drawer vtable
/// (`{ short delta; short; fn }`, 8 bytes each) at `+0x2d8`, `+0x270`, `+0x278`.
const SLOT_IS_CULLED: u32 = 0x2d8 / 8;
const SLOT_SPRITE: u32 = 0x270 / 8;
const SLOT_ROTATED_SPRITE: u32 = 0x278 / 8;
/// The GS state template copied into each halo packet, and the packet's size.
const STATE_TEMPLATE: u32 = 0x0050_1420;
const PACKET_SIZE: u32 = 0x14;
/// The first texture word's index is `0x25` words into the texture block.
const TEXTURE_BIAS: u32 = 0x25;
/// The radians-to-units factor of the rotated sprite (`gp - 0x3f98`).
const SPIN_SCALE: u32 = GP_ADDR - 0x3f98;
/// The modes whose rotated quad is drawn twice (mirrored).
const MIRROR_MODES: [u32; 2] = [1, 4];
/// The lent buffer the halo drawer lays its vectors out in (the old frame's offsets).
const HALO_FRAME: u32 = 0x70;

/// `SSXStatsMan_StaticInitDestroy` acts on this mode only.
const INIT_MODE: u32 = 0xffff;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn vector(c: &mut Cpu, at: u32) -> [u32; 4] {
    let q = c.bus.read128(at);
    std::array::from_fn(|l| (q >> (32 * l)) as u32)
}

/// [`gvcall`] with register arguments past the fourth (`t0`, `t1`, `t2`).
fn gvcall_t(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, a: &[u32], t: &[u32]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[[T0, T1, T2][i]][0] = sx(*v);
    }
    gvcall(c, obj, vtoff, slot, a)
}

// --- The world. --------------------------------------------------------------------------------

/// `void* World_GetInstancesMan(void)` (0x2d1ce0): the world's instance manager's instances
/// block (`world->+0x84->+0x88`).
pub fn world_get_instances_man(c: &mut Cpu) -> u32 {
    let world = rd32(c, WORLD_PTR);
    let man = rd32(c, world + WORLD_INSTANCES_MAN);
    c.read_object::<GameModule, _>(man, |g| g.instance_man)
}

/// `void* World_GetAvalancheMatrix(void* a0, void* a1)` (0x2d1cf0): forwards its arguments
/// (all four registers) to `Avalanche_GetObjectMatrix`; its answer.
pub fn world_get_avalanche_matrix(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, AVALANCHE_GET_OBJECT_MATRIX, a)
}

/// `int World_IsOccluded(sQ128* p)` (0x2d2058): over the occlusion manager
/// (`*(world + 0x84) -> +0x8c`), is the sphere at `p` (centre, radius) inside the volume behind a
/// curtain whose bit is set in the candidate mask? The planes of a volume are at `+0x50..+0x90`.
pub fn world_is_occluded(c: &mut Cpu, p: u32) -> bool {
    let world = rd32(c, WORLD_PTR);
    let man = rd32(c, world + WORLD_INSTANCES_MAN);
    let occ = c.read_object::<GameModule, _>(man, |g| g.occlusion_man);
    let mut curtains = c.read_object::<OcclusionMan, _>(occ, |man| man.active_in(man.mask));
    curtains.any(|(_, curtain)| {
        let planes = curtain.wrapping_add(CURTAIN_PLANES);
        let volume = PlaneSet::new(std::array::from_fn(|k| {
            vector(c, planes.wrapping_add(0x10 * k as u32))
        }));
        volume.holds(vector(c, p))
    })
}

// --- The stats manager. ------------------------------------------------------------------------

/// `void* SSXStatsMan_Create()` (0x2d2100): allocate the one-byte stats manager and construct
/// it; the constructor's answer.
pub fn stats_man_create(c: &mut Cpu) -> R<u32> {
    let mem =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, STATS_MAN_SIZE, STATS_MAN_TAG, 0, 0)?;
    call_stats_man_ctor(c, mem)
}

/// `SSXStatsMan* SSXStatsMan_ctor(SSXStatsMan* self)` (0x2d21c0): publish the singleton pointer;
/// `self`.
pub fn stats_man_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, STATS_MAN_PTR, this);
    this
}

/// One store of the static initialiser: a word or a byte, an immediate or a word copied from
/// the game's literal pool.
#[derive(Clone, Copy)]
enum Op {
    /// `*dst = value` (word).
    Imm(u32, u32),
    /// `*dst = *src` (word).
    Copy(u32, u32),
    /// `*(u8*)dst = value`.
    Byte(u32, u32),
}

/// The stores `SSXStatsMan_StaticInitDestroy` makes, in the old body's order (the byte and the
/// word at `gp + 0x23c0` and `gp + 0x23c8` overlap, so the order matters): the stats manager's
/// float and integer tables at `0x4d4da0..0x4d53ec` and the byte and word slots at
/// `gp + 0x2360..`. Extracted from the old body by running its straight-line code over symbolic
/// registers (each store is either an immediate or a word loaded from the literal pool below
/// `gp`).
const INIT_OPS: &[Op] = &[
    Op::Copy(0x004d4db0, GP_ADDR - 0x3f94),
    Op::Copy(0x004d4dc0, GP_ADDR - 0x3f90),
    Op::Copy(0x004d4dd0, GP_ADDR - 0x3f8c),
    Op::Copy(0x004d4ddc, GP_ADDR - 0x3f88),
    Op::Copy(0x004d4df0, GP_ADDR - 0x3f84),
    Op::Copy(0x004d4de0, GP_ADDR - 0x3f80),
    Op::Copy(0x004d4e00, GP_ADDR - 0x3f7c),
    Op::Copy(0x004d4e0c, GP_ADDR - 0x3f78),
    Op::Copy(0x004d4e20, GP_ADDR - 0x3f74),
    Op::Copy(0x004d4e10, GP_ADDR - 0x3f70),
    Op::Imm(0x004d4da0, 0x3f800000),
    Op::Imm(0x004d4dac, 0x3f000000),
    Op::Imm(0x004d4dbc, 0x00000000),
    Op::Imm(0x004d4dcc, 0x00000000),
    Op::Copy(0x004d4dd4, GP_ADDR - 0x3f6c),
    Op::Copy(0x004d4dd8, GP_ADDR - 0x3f68),
    Op::Copy(0x004d4de4, GP_ADDR - 0x3f64),
    Op::Copy(0x004d4de8, GP_ADDR - 0x3f60),
    Op::Imm(0x004d4dec, 0x00000000),
    Op::Imm(0x004d4dfc, 0x00000000),
    Op::Copy(0x004d4e04, GP_ADDR - 0x3f5c),
    Op::Copy(0x004d4e08, GP_ADDR - 0x3f58),
    Op::Copy(0x004d4e14, GP_ADDR - 0x3f54),
    Op::Imm(0x004d4e1c, 0x3f800000),
    Op::Imm(0x004d4da4, 0x3f800000),
    Op::Imm(0x004d4da8, 0x3f800000),
    Op::Imm(0x004d4db4, 0x3f800000),
    Op::Imm(0x004d4db8, 0x3f800000),
    Op::Imm(0x004d4dc4, 0x3f800000),
    Op::Imm(0x004d4dc8, 0x3f800000),
    Op::Imm(0x004d4df4, 0x3f800000),
    Op::Imm(0x004d4df8, 0x3f800000),
    Op::Imm(0x004d4e18, 0x3f800000),
    Op::Copy(0x004d4e24, GP_ADDR - 0x3f50),
    Op::Copy(0x004d4e30, GP_ADDR - 0x3f4c),
    Op::Copy(0x004d4e3c, GP_ADDR - 0x3f48),
    Op::Copy(0x004d4e6c, GP_ADDR - 0x3f44),
    Op::Copy(0x004d4e28, GP_ADDR - 0x3f40),
    Op::Imm(0x004d4e2c, 0x00000000),
    Op::Copy(0x004d4e34, GP_ADDR - 0x3f3c),
    Op::Copy(0x004d4e38, GP_ADDR - 0x3f38),
    Op::Imm(0x004d4e40, 0x3f800000),
    Op::Imm(0x004d4e4c, 0x3f800000),
    Op::Imm(0x004d4e50, 0x3f800000),
    Op::Imm(0x004d4e5c, 0x00000000),
    Op::Imm(0x004d4e60, 0x3f800000),
    Op::Copy(0x004d4e68, GP_ADDR - 0x3f34),
    Op::Imm(0x004d4e70, 0x3f800000),
    Op::Imm(0x004d4e7c, 0x3f800000),
    Op::Imm(0x004d4e80, 0x3f800000),
    Op::Imm(0x004d4e8c, 0x3f800000),
    Op::Imm(0x004d4e90, 0x3f800000),
    Op::Imm(0x004d4e9c, 0x00000000),
    Op::Imm(0x004d4ea0, 0x3f800000),
    Op::Imm(0x004d4e44, 0x3f800000),
    Op::Imm(0x004d4e48, 0x3f800000),
    Op::Imm(0x004d4e54, 0x00000000),
    Op::Imm(0x004d4e58, 0x00000000),
    Op::Copy(0x004d4e64, GP_ADDR - 0x3f44),
    Op::Imm(0x004d4e74, 0x3f800000),
    Op::Imm(0x004d4e78, 0x3f800000),
    Op::Imm(0x004d4e84, 0x3f800000),
    Op::Imm(0x004d4e88, 0x3f800000),
    Op::Imm(0x004d4e94, 0x00000000),
    Op::Imm(0x004d4e98, 0x00000000),
    Op::Imm(0x004d4ea4, 0x00000000),
    Op::Imm(0x004d4ea8, 0x00000000),
    Op::Imm(0x004d4eac, 0x00000000),
    Op::Copy(0x004d4efc, GP_ADDR - 0x3f30),
    Op::Copy(0x004d4f10, GP_ADDR - 0x3f2c),
    Op::Imm(0x004d4eb0, 0x3f800000),
    Op::Imm(0x004d4ebc, 0x3f800000),
    Op::Imm(0x004d4ec0, 0x3f800000),
    Op::Imm(0x004d4ecc, 0x3f000000),
    Op::Imm(0x004d4ed0, 0x3f800000),
    Op::Imm(0x004d4edc, 0x3f000000),
    Op::Imm(0x004d4ee0, 0x3f800000),
    Op::Imm(0x004d4eec, 0x3f000000),
    Op::Imm(0x004d4ef0, 0x3f800000),
    Op::Copy(0x004d4ef4, GP_ADDR - 0x3f28),
    Op::Copy(0x004d4ef8, GP_ADDR - 0x3f24),
    Op::Imm(0x004d4f00, 0x3f800000),
    Op::Copy(0x004d4f08, GP_ADDR - 0x3f20),
    Op::Imm(0x004d4f0c, 0x00000000),
    Op::Copy(0x004d4f14, GP_ADDR - 0x3f1c),
    Op::Copy(0x004d4f18, GP_ADDR - 0x3f18),
    Op::Imm(0x004d4f1c, 0x00000000),
    Op::Imm(0x004d4f20, 0x3f800000),
    Op::Imm(0x004d4f2c, 0x3f800000),
    Op::Imm(0x004d4f30, 0x3f800000),
    Op::Imm(0x004d4eb4, 0x3f800000),
    Op::Imm(0x004d4eb8, 0x3f800000),
    Op::Imm(0x004d4ec4, 0x3f000000),
    Op::Imm(0x004d4ec8, 0x3f800000),
    Op::Imm(0x004d4ed4, 0x3f000000),
    Op::Imm(0x004d4ed8, 0x3f800000),
    Op::Imm(0x004d4ee4, 0x3f000000),
    Op::Imm(0x004d4ee8, 0x3f800000),
    Op::Imm(0x004d4f04, 0x3f800000),
    Op::Imm(0x004d4f24, 0x3f800000),
    Op::Imm(0x004d4f28, 0x3f800000),
    Op::Imm(0x004d4f34, 0x3f800000),
    Op::Copy(0x004d4f5c, GP_ADDR - 0x3f14),
    Op::Copy(0x004d4f7c, GP_ADDR - 0x3f10),
    Op::Copy(0x004d4f38, GP_ADDR - 0x3f0c),
    Op::Imm(0x004d4f3c, 0x00000000),
    Op::Imm(0x004d4f40, 0x3f800000),
    Op::Imm(0x004d4f50, 0x3f800000),
    Op::Imm(0x004d4f60, 0x3f800000),
    Op::Copy(0x004d4f44, GP_ADDR - 0x3f08),
    Op::Copy(0x004d4f48, GP_ADDR - 0x3f04),
    Op::Copy(0x004d4f54, GP_ADDR - 0x3f00),
    Op::Copy(0x004d4f58, GP_ADDR - 0x3efc),
    Op::Imm(0x004d4f4c, 0x00000000),
    Op::Copy(0x004d4f68, GP_ADDR - 0x3ef8),
    Op::Imm(0x004d4f6c, 0x3f800000),
    Op::Imm(0x004d4f70, 0x3f800000),
    Op::Copy(0x004d4f74, GP_ADDR - 0x3ef4),
    Op::Imm(0x004d4f80, 0x3f800000),
    Op::Imm(0x004d4f8c, 0x3f800000),
    Op::Imm(0x004d4f90, 0x3f800000),
    Op::Imm(0x004d4f9c, 0x3f800000),
    Op::Imm(0x004d4fa0, 0x3f800000),
    Op::Copy(0x004d4fa8, GP_ADDR - 0x3eec),
    Op::Copy(0x004d4fa4, GP_ADDR - 0x3ef0),
    Op::Imm(0x004d4fac, 0x00000000),
    Op::Imm(0x004d4fb0, 0x3f800000),
    Op::Copy(0x004d4f64, GP_ADDR - 0x3ee8),
    Op::Imm(0x004d4f78, 0x3f800000),
    Op::Imm(0x004d4f84, 0x3f800000),
    Op::Imm(0x004d4f88, 0x3f800000),
    Op::Imm(0x004d4f94, 0x3f800000),
    Op::Imm(0x004d4f98, 0x3f800000),
    Op::Imm(0x004d4fb4, 0x3f800000),
    Op::Imm(0x004d4fb8, 0x3f800000),
    Op::Imm(0x004d4fbc, 0x3f800000),
    Op::Copy(0x004d4ff0, GP_ADDR - 0x3ee4),
    Op::Copy(0x004d500c, GP_ADDR - 0x3ee0),
    Op::Copy(0x004d501c, GP_ADDR - 0x3edc),
    Op::Copy(0x004d503c, GP_ADDR - 0x3ed8),
    Op::Imm(0x004d4fc0, 0x3f800000),
    Op::Copy(0x004d4fc4, GP_ADDR - 0x3ed4),
    Op::Imm(0x004d4fcc, 0x00000000),
    Op::Imm(0x004d4fd0, 0x3f800000),
    Op::Imm(0x004d4fdc, 0x3f800000),
    Op::Imm(0x004d4fe0, 0x3f800000),
    Op::Imm(0x004d4fec, 0x00000000),
    Op::Imm(0x004d4ffc, 0x00000000),
    Op::Imm(0x004d5000, 0x3f800000),
    Op::Copy(0x004d5008, GP_ADDR - 0x3ecc),
    Op::Copy(0x004d5004, GP_ADDR - 0x3ed0),
    Op::Imm(0x004d5010, 0x3f800000),
    Op::Copy(0x004d5014, GP_ADDR - 0x3ec8),
    Op::Imm(0x004d5020, 0x3f800000),
    Op::Copy(0x004d5028, GP_ADDR - 0x3ec4),
    Op::Imm(0x004d502c, 0x00000000),
    Op::Imm(0x004d5030, 0x3f800000),
    Op::Copy(0x004d5034, GP_ADDR - 0x3ec0),
    Op::Imm(0x004d5040, 0x3f800000),
    Op::Imm(0x004d4fc8, 0x3f800000),
    Op::Imm(0x004d4fd4, 0x3f800000),
    Op::Imm(0x004d4fd8, 0x3f800000),
    Op::Imm(0x004d4fe8, 0x00000000),
    Op::Imm(0x004d4fe4, 0x3f800000),
    Op::Imm(0x004d4ff4, 0x00000000),
    Op::Imm(0x004d4ff8, 0x00000000),
    Op::Imm(0x004d5018, 0x3f800000),
    Op::Imm(0x004d5024, 0x3f800000),
    Op::Imm(0x004d5038, 0x3f800000),
    Op::Imm(0x004d5044, 0x3f800000),
    Op::Copy(0x004d505c, GP_ADDR - 0x3ee8),
    Op::Copy(0x004d509c, GP_ADDR - 0x3ebc),
    Op::Copy(0x004d50ac, GP_ADDR - 0x3eb8),
    Op::Imm(0x004d504c, 0x3f800000),
    Op::Imm(0x004d5050, 0x3f800000),
    Op::Imm(0x004d5060, 0x3f800000),
    Op::Imm(0x004d506c, 0x00000000),
    Op::Imm(0x004d5070, 0x3f800000),
    Op::Imm(0x004d507c, 0x00000000),
    Op::Imm(0x004d5080, 0x3f800000),
    Op::Imm(0x004d508c, 0x00000000),
    Op::Imm(0x004d5090, 0x3f800000),
    Op::Copy(0x004d5094, GP_ADDR - 0x3eb4),
    Op::Imm(0x004d50a0, 0x3f800000),
    Op::Copy(0x004d50a8, GP_ADDR - 0x3eb0),
    Op::Imm(0x004d50b0, 0x3f800000),
    Op::Copy(0x004d50b8, GP_ADDR - 0x3eac),
    Op::Imm(0x004d50bc, 0x00000000),
    Op::Imm(0x004d50c0, 0x3f800000),
    Op::Copy(0x004d50c4, GP_ADDR - 0x3ea8),
    Op::Copy(0x004d50c8, GP_ADDR - 0x3ea4),
    Op::Imm(0x004d5048, 0x3f800000),
    Op::Copy(0x004d5054, GP_ADDR - 0x3ee8),
    Op::Imm(0x004d5058, 0x3f800000),
    Op::Imm(0x004d5064, 0x3f800000),
    Op::Imm(0x004d5068, 0x00000000),
    Op::Imm(0x004d5074, 0x3f800000),
    Op::Imm(0x004d5078, 0x00000000),
    Op::Imm(0x004d5084, 0x3f800000),
    Op::Imm(0x004d5088, 0x00000000),
    Op::Imm(0x004d5098, 0x3f800000),
    Op::Imm(0x004d50a4, 0x3f800000),
    Op::Imm(0x004d50b4, 0x3f800000),
    Op::Imm(0x004d50cc, 0x00000000),
    Op::Copy(0x004d50ec, GP_ADDR - 0x3ea0),
    Op::Copy(0x004d50fc, GP_ADDR - 0x3e9c),
    Op::Imm(0x004d50d0, 0x3f800000),
    Op::Copy(0x004d50d4, GP_ADDR - 0x3e98),
    Op::Copy(0x004d50d8, GP_ADDR - 0x3e94),
    Op::Imm(0x004d50dc, 0x00000000),
    Op::Imm(0x004d50e0, 0x3f800000),
    Op::Copy(0x004d50e4, GP_ADDR - 0x3e90),
    Op::Copy(0x004d50e8, GP_ADDR - 0x3e8c),
    Op::Imm(0x004d50f0, 0x3f800000),
    Op::Copy(0x004d50f4, GP_ADDR - 0x3e88),
    Op::Copy(0x004d50f8, GP_ADDR - 0x3e84),
    Op::Imm(0x004d5100, 0x3f800000),
    Op::Imm(0x004d510c, 0x00000000),
    Op::Imm(0x004d5110, 0x3f800000),
    Op::Imm(0x004d511c, 0x00000000),
    Op::Imm(0x004d5120, 0x00000000),
    Op::Copy(0x004d513c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5140, 0x00000000),
    Op::Imm(0x004d5104, 0x00000000),
    Op::Imm(0x004d5108, 0x3f800000),
    Op::Imm(0x004d5114, 0x3f800000),
    Op::Imm(0x004d5118, 0x00000000),
    Op::Copy(0x004d5124, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5128, 0x42200000),
    Op::Copy(0x004d512c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5130, 0x42a00000),
    Op::Copy(0x004d5134, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5138, 0x42f00000),
    Op::Copy(0x004d5144, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5148, 0x42200000),
    Op::Copy(0x004d514c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5150, 0x42a00000),
    Op::Copy(0x004d5154, GP_ADDR - 0x3e74),
    Op::Copy(0x004d515c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5160, 0x00000000),
    Op::Copy(0x004d517c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5180, 0x00000000),
    Op::Copy(0x004d519c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d51a0, 0x00000000),
    Op::Copy(0x004d51bc, GP_ADDR - 0x3e80),
    Op::Imm(0x004d51c0, 0x00000000),
    Op::Imm(0x004d5158, 0x42f00000),
    Op::Copy(0x004d5164, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5168, 0x42200000),
    Op::Copy(0x004d516c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5170, 0x42a00000),
    Op::Copy(0x004d5174, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5178, 0x42f00000),
    Op::Copy(0x004d5184, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5188, 0x42200000),
    Op::Copy(0x004d518c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5190, 0x42a00000),
    Op::Copy(0x004d5194, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5198, 0x42f00000),
    Op::Copy(0x004d51a4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d51a8, 0x42200000),
    Op::Copy(0x004d51ac, GP_ADDR - 0x3e78),
    Op::Imm(0x004d51b0, 0x42a00000),
    Op::Copy(0x004d51b4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d51b8, 0x42f00000),
    Op::Copy(0x004d51c4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d51c8, 0x42200000),
    Op::Copy(0x004d51cc, GP_ADDR - 0x3e78),
    Op::Imm(0x004d51d0, 0x42a00000),
    Op::Copy(0x004d51d4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d51d8, 0x42f00000),
    Op::Copy(0x004d51dc, GP_ADDR - 0x3e80),
    Op::Imm(0x004d51e0, 0x00000000),
    Op::Copy(0x004d51fc, GP_ADDR - 0x3e80),
    Op::Copy(0x004d521c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5220, 0x00000000),
    Op::Copy(0x004d523c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5240, 0x00000000),
    Op::Copy(0x004d525c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5260, 0x00000000),
    Op::Copy(0x004d51e4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d51e8, 0x42200000),
    Op::Copy(0x004d51ec, GP_ADDR - 0x3e78),
    Op::Imm(0x004d51f0, 0x42a00000),
    Op::Copy(0x004d51f4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d51f8, 0x42f00000),
    Op::Imm(0x004d5200, 0x00000000),
    Op::Copy(0x004d5204, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5208, 0x42200000),
    Op::Copy(0x004d520c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5210, 0x42a00000),
    Op::Copy(0x004d5214, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5218, 0x42f00000),
    Op::Copy(0x004d5224, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5228, 0x42200000),
    Op::Copy(0x004d522c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5230, 0x42a00000),
    Op::Copy(0x004d5234, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5238, 0x42f00000),
    Op::Copy(0x004d5244, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5248, 0x42200000),
    Op::Copy(0x004d524c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5250, 0x42a00000),
    Op::Copy(0x004d5254, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5258, 0x42f00000),
    Op::Copy(0x004d5264, GP_ADDR - 0x3e7c),
    Op::Copy(0x004d527c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5280, 0x00000000),
    Op::Copy(0x004d529c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d52a0, 0x00000000),
    Op::Copy(0x004d52bc, GP_ADDR - 0x3e80),
    Op::Imm(0x004d52c0, 0x00000000),
    Op::Copy(0x004d52dc, GP_ADDR - 0x3e80),
    Op::Imm(0x004d52e0, 0x00000000),
    Op::Imm(0x004d5268, 0x42200000),
    Op::Copy(0x004d526c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5270, 0x42a00000),
    Op::Copy(0x004d5274, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5278, 0x42f00000),
    Op::Copy(0x004d5284, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5288, 0x42200000),
    Op::Copy(0x004d528c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5290, 0x42a00000),
    Op::Copy(0x004d5294, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5298, 0x42f00000),
    Op::Copy(0x004d52a4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d52a8, 0x42200000),
    Op::Copy(0x004d52ac, GP_ADDR - 0x3e78),
    Op::Imm(0x004d52b0, 0x42a00000),
    Op::Copy(0x004d52b4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d52b8, 0x42f00000),
    Op::Copy(0x004d52c4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d52c8, 0x42200000),
    Op::Copy(0x004d52cc, GP_ADDR - 0x3e78),
    Op::Imm(0x004d52d0, 0x42a00000),
    Op::Copy(0x004d52d4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d52d8, 0x42f00000),
    Op::Copy(0x004d52e4, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d52e8, 0x42200000),
    Op::Copy(0x004d52ec, GP_ADDR - 0x3e78),
    Op::Copy(0x004d52fc, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5300, 0x00000000),
    Op::Copy(0x004d531c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5320, 0x00000000),
    Op::Copy(0x004d533c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5340, 0x00000000),
    Op::Copy(0x004d535c, GP_ADDR - 0x3e80),
    Op::Imm(0x004d5360, 0x00000000),
    Op::Copy(0x004d5364, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5368, 0x42200000),
    Op::Copy(0x004d536c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5370, 0x42a00000),
    Op::Imm(0x004d52f0, 0x42a00000),
    Op::Copy(0x004d52f4, GP_ADDR - 0x3e74),
    Op::Imm(0x004d52f8, 0x42f00000),
    Op::Copy(0x004d5304, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5308, 0x42200000),
    Op::Copy(0x004d530c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5310, 0x42a00000),
    Op::Copy(0x004d5314, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5318, 0x42f00000),
    Op::Copy(0x004d5324, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5328, 0x42200000),
    Op::Copy(0x004d532c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5330, 0x42a00000),
    Op::Copy(0x004d5334, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5338, 0x42f00000),
    Op::Copy(0x004d5344, GP_ADDR - 0x3e7c),
    Op::Imm(0x004d5348, 0x42200000),
    Op::Copy(0x004d534c, GP_ADDR - 0x3e78),
    Op::Imm(0x004d5350, 0x42a00000),
    Op::Copy(0x004d5354, GP_ADDR - 0x3e74),
    Op::Imm(0x004d5358, 0x42f00000),
    Op::Copy(0x004d5374, GP_ADDR - 0x3e74),
    Op::Byte(GP_ADDR + 0x2360, 0x0),
    Op::Copy(0x004d537c, GP_ADDR - 0x3e80),
    Op::Copy(0x004d5380, GP_ADDR - 0x3e70),
    Op::Copy(0x004d538c, GP_ADDR - 0x3e6c),
    Op::Imm(0x004d53a0, 0x3f000000),
    Op::Copy(0x004d53a8, GP_ADDR - 0x3e68),
    Op::Imm(0x004d53dc, 0x00000000),
    Op::Imm(0x004d53e0, 0x3f800000),
    Op::Copy(0x004d53ec, GP_ADDR - 0x3e64),
    Op::Imm(0x004d5378, 0x42f00000),
    Op::Copy(0x004d5388, GP_ADDR - 0x3e60),
    Op::Copy(0x004d5390, GP_ADDR - 0x3e68),
    Op::Imm(0x004d539c, 0x3f800000),
    Op::Copy(0x004d53a4, GP_ADDR - 0x3e5c),
    Op::Copy(0x004d53b0, GP_ADDR - 0x3e58),
    Op::Copy(0x004d53b4, GP_ADDR - 0x3e58),
    Op::Copy(0x004d53b8, GP_ADDR - 0x3e54),
    Op::Imm(0x004d53c0, 0x3f800000),
    Op::Copy(0x004d53c8, GP_ADDR - 0x3e54),
    Op::Copy(0x004d53cc, GP_ADDR - 0x3e50),
    Op::Imm(0x004d53d0, 0x3f800000),
    Op::Copy(0x004d53e8, GP_ADDR - 0x3e50),
    Op::Copy(0x004d5384, GP_ADDR - 0x3e60),
    Op::Imm(0x004d5394, 0x3f000000),
    Op::Imm(0x004d5398, 0x3f000000),
    Op::Copy(0x004d53c4, GP_ADDR - 0x3e54),
    Op::Imm(0x004d53d4, 0x00000000),
    Op::Imm(0x004d53d8, 0x00000000),
    Op::Copy(0x004d53e4, GP_ADDR - 0x3e50),
    Op::Imm(GP_ADDR + 0x235c, 0x00000000),
    Op::Imm(GP_ADDR + 0x2358, 0x00000000),
    Op::Imm(GP_ADDR + 0x2360, 0x00000000),
    Op::Byte(GP_ADDR + 0x2378, 0x3),
    Op::Byte(GP_ADDR + 0x2370, 0x2),
    Op::Byte(GP_ADDR + 0x2380, 0x4),
    Op::Byte(GP_ADDR + 0x2388, 0x5),
    Op::Byte(GP_ADDR + 0x2390, 0x6),
    Op::Byte(GP_ADDR + 0x2398, 0x7),
    Op::Byte(GP_ADDR + 0x23a0, 0x8),
    Op::Byte(GP_ADDR + 0x23a8, 0x9),
    Op::Byte(GP_ADDR + 0x23b0, 0xa),
    Op::Byte(GP_ADDR + 0x23b8, 0xb),
    Op::Byte(GP_ADDR + 0x2368, 0x1),
    Op::Imm(GP_ADDR + 0x23b0, 0x00000a0a),
    Op::Imm(GP_ADDR + 0x23b8, 0x00000b0b),
    Op::Imm(GP_ADDR + 0x2368, 0x00000101),
    Op::Imm(GP_ADDR + 0x2370, 0x00000202),
    Op::Imm(GP_ADDR + 0x2378, 0x00000303),
    Op::Imm(GP_ADDR + 0x2380, 0x00000404),
    Op::Imm(GP_ADDR + 0x2388, 0x00000505),
    Op::Imm(GP_ADDR + 0x2390, 0x00000606),
    Op::Imm(GP_ADDR + 0x2398, 0x00000707),
    Op::Imm(GP_ADDR + 0x23a0, 0x00000808),
    Op::Imm(GP_ADDR + 0x23a8, 0x00000909),
    Op::Byte(GP_ADDR + 0x23c0, 0xc),
    Op::Byte(GP_ADDR + 0x23c8, 0xd),
    Op::Imm(GP_ADDR + 0x23c0, 0x00000c0c),
    Op::Imm(GP_ADDR + 0x23c8, 0x00000d0d),
];

/// `void SSXStatsMan_StaticInitDestroy(int init, int mode)` (0x2d2988): when `mode == 0xffff` and
/// `init != 0`, fill the stats manager's static tables ([`INIT_OPS`]); otherwise nothing.
pub fn stats_man_static_init_destroy(c: &mut Cpu, init: u32, mode: u32) {
    if mode != INIT_MODE || init == 0 {
        return;
    }
    for op in INIT_OPS {
        match *op {
            Op::Imm(dst, v) => wr32(c, dst, v),
            Op::Copy(dst, src) => {
                let v = rd32(c, src);
                wr32(c, dst, v);
            }
            Op::Byte(dst, v) => c.sb(dst, v as u64),
        }
    }
}

/// `SSXStatsMan` global constructor (0x2d4060): `SSXStatsMan_StaticInitDestroy(1, 0xffff)`.
pub fn stats_man_global_ctors(c: &mut Cpu) -> R<()> {
    call_stats_man_static_init_destroy(c, 1, INIT_MODE)?;
    Ok(())
}

// --- The halo drawer. --------------------------------------------------------------------------

/// `void HaloModifier_DrawQuad(const Vec4* pos, void* tex, int mode, float size, float spin)`
/// (0x2d1d10): draw a camera-facing halo sprite. Unless the world drawer's visibility test
/// rejects `pos`, append a GS packet to the render context's packet: the GS state template with
/// its header patched (additive alpha blend, primitive 0x1c, ...) and the texture word of
/// `mode` at `+0x10`. Then the quad: with no spin one call to the drawer's sprite method, else
/// its rotated-quad method with the angle `spin * k`, and for modes 1 and 4 a second, mirrored
/// one (`-spin * k`). The cursor then steps back over the packet.
pub fn halo_draw_quad(
    c: &mut Cpu,
    pos: u32,
    tex: u32,
    mode: u32,
    size: FpuF32,
    spin: FpuF32,
) -> R<()> {
    let world = rd32(c, WORLD_DRAWER_PTR);
    c.f[12] = size.0;
    c.f[13] = spin.0;
    // `a2` is still the mode and `a3` the world at the call.
    if gvcall(c, world, CTX_DRAWER, SLOT_IS_CULLED, &[pos, mode, world])? != 0 {
        return Ok(());
    }
    let ctx = rd32(c, RENDER_CTX_PTR);
    // Real boundary: the colour and the size/uv vectors are lent to the drawer's sprite methods.
    lend(c, HALO_FRAME, |c, buf| {
        // The quad's colour: the texture's four words rotated (w, x, y, z).
        let words = [
            rd32(c, tex + 0x8),
            rd32(c, tex + 0xc),
            rd32(c, tex),
            rd32(c, tex + 0x4),
        ];
        wr32(c, buf, words[1]);
        wr32(c, buf + 0x4, words[2]);
        wr32(c, buf + 0x8, words[3]);
        wr32(c, buf + 0xc, words[0]);
        // The packet: advance the cursor and copy the GS state template into the new slot.
        let cur = rd32(c, ctx + CTX_PACKET);
        let packet = cur.wrapping_add(PACKET_SIZE);
        wr32(c, ctx + CTX_PACKET, packet);
        for i in 0..PACKET_SIZE {
            let b = c.lbu(STATE_TEMPLATE + i);
            c.sb(packet.wrapping_add(i), b);
        }
        // Patch the header words (`+0x4`, `+0x8`) of the new packet.
        let mut w4 = rd32(c, packet + 0x4);
        let mut w8 = rd32(c, packet + 0x8);
        w4 = (w4 & 0xffbf_ffff) | 0x0040_0000;
        w4 &= 0xffff_fffc;
        w8 &= 0xe000_03ff;
        w4 = (w4 & 0xffff_ff83) | 0x1c;
        w8 = (w8 & 0xffff_fc1f) | 0x100;
        w4 = (w4 & 0xfe7f_ffff) | 0x0080_0000;
        w4 &= 0xffcf_ffff;
        w4 = (w4 & 0xfff0_0fff) | 0x1_4000;
        wr32(c, packet + 0x4, w4);
        wr32(c, packet + 0x8, w8);
        // The texture word of the mode, halfword-stored at `+0x10`.
        let texture = rd32(
            c,
            ctx.wrapping_add((mode.wrapping_add(TEXTURE_BIAS)) << 2)
                .wrapping_add(CTX_TEXTURES),
        );
        c.sh(packet.wrapping_add(0x10), texture as u64);

        let spinless = spin.eq_s(FpuF32::ZERO);
        let one = FpuF32::ONE.0;
        c.f[12] = size.0;
        c.f[13] = spin.0;
        if spinless {
            // drawer->Sprite(pos, &{size, size}, &{0, 0}, &{1, 1}, &colour).
            for (at, v) in [
                (0x10, size.0),
                (0x14, size.0),
                (0x20, 0),
                (0x24, 0),
                (0x60, one),
                (0x64, one),
            ] {
                wr32(c, buf + at, v);
            }
            gvcall_t(
                c,
                ctx,
                CTX_DRAWER,
                SLOT_SPRITE,
                &[pos, buf + 0x10, buf + 0x20],
                &[buf + 0x60, buf],
            )?;
        } else {
            // drawer->RotatedSprite(pos, &{size, size}, &{0, 0}, &{1, 1}, &colour, 1, spin * k).
            let k = FpuF32(rd32(c, SPIN_SCALE));
            for (at, v) in [
                (0x10, size.0),
                (0x14, size.0),
                (0x20, 0),
                (0x24, 0),
                (0x30, one),
                (0x34, one),
            ] {
                wr32(c, buf + at, v);
            }
            c.f[12] = (spin * k).0;
            gvcall_t(
                c,
                ctx,
                CTX_DRAWER,
                SLOT_ROTATED_SPRITE,
                &[pos, buf + 0x10, buf + 0x20],
                &[buf + 0x30, buf, 1],
            )?;
            if MIRROR_MODES.contains(&mode) {
                // The mirrored quad (angle `-spin * k`).
                for (at, v) in [
                    (0x10, size.0),
                    (0x14, size.0),
                    (0x40, 0),
                    (0x44, 0),
                    (0x50, one),
                    (0x54, one),
                ] {
                    wr32(c, buf + at, v);
                }
                c.f[12] = ((-spin) * k).0;
                gvcall_t(
                    c,
                    ctx,
                    CTX_DRAWER,
                    SLOT_ROTATED_SPRITE,
                    &[pos, buf + 0x10, buf + 0x40],
                    &[buf + 0x50, buf, 1],
                )?;
            }
        }
        // Step the cursor back over the drawn packet.
        let cursor = rd32(c, ctx + CTX_PACKET);
        wr32(c, ctx + CTX_PACKET, cursor.wrapping_sub(PACKET_SIZE));
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_get_instances_man(c: &mut Cpu) {
    adapt(c, e_world_get_instances_man)
}

fn e_world_get_instances_man(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(world_get_instances_man(c)))
}

fn a_world_get_avalanche_matrix(c: &mut Cpu) {
    adapt(c, e_world_get_avalanche_matrix)
}

fn e_world_get_avalanche_matrix(c: &mut Cpu, args: &Args) -> Done {
    let a = [args.w(0), args.w(1), args.w(2), args.w(3)];
    Ok(Out::word(world_get_avalanche_matrix(c, a)?))
}

fn a_world_is_occluded(c: &mut Cpu) {
    adapt(c, e_world_is_occluded)
}

fn e_world_is_occluded(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_is_occluded(c, a.w(0)) as u32))
}

fn a_stats_man_create(c: &mut Cpu) {
    adapt(c, e_stats_man_create)
}

fn e_stats_man_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(stats_man_create(c)?))
}

/// `StatsProcess_UpdateStub` (0x2d21b0) and `StatsProcess_RenderStub` (0x2d21b8): empty hooks.
fn a_empty(c: &mut Cpu) {
    ret(c);
}

fn a_stats_man_ctor(c: &mut Cpu) {
    adapt(c, e_stats_man_ctor)
}

fn e_stats_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stats_man_ctor(c, a.w(0))))
}

fn a_halo_draw_quad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (size, spin) = (FpuF32(c.f[12]), FpuF32(c.f[13]));
    let r = halo_draw_quad(c, arg(c, 0), arg(c, 1), arg(c, 2), size, spin);
    done_void(c, ra, r);
}

/// `SSXStatsMan_DebugPrintf` (0x2d2948): a variadic do-nothing that returns its first argument
/// (the old body only spilled the other argument registers to its own frame).
fn a_stats_man_debug_printf(c: &mut Cpu) {
    adapt(c, e_stats_man_debug_printf)
}

fn e_stats_man_debug_printf(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(arg(c, 0)))
}

fn a_stats_man_static_init_destroy(c: &mut Cpu) {
    adapt(c, e_stats_man_static_init_destroy)
}

fn e_stats_man_static_init_destroy(c: &mut Cpu, a: &Args) -> Done {
    stats_man_static_init_destroy(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_stats_man_global_ctors(c: &mut Cpu) {
    adapt(c, e_stats_man_global_ctors)
}

fn e_stats_man_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    stats_man_global_ctors(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXStatsMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stats_man_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d21c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stats_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = stats_man_ctor(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXStatsMan_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stats_man_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d2988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stats_man_static_init_destroy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        stats_man_static_init_destroy(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXStatsMan_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stats_man_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d2100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stats_man_create)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stats_man_create(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_1ce0,
        a_world_get_instances_man,
        "World_GetInstancesMan",
    ),
    (0x002d_2058, a_world_is_occluded, "World_IsOccluded"),
    (0x002d_2100, a_stats_man_create, "SSXStatsMan_Create"),
    (0x002d_21b0, a_empty, "StatsProcess_UpdateStub"),
    (0x002d_21b8, a_empty, "StatsProcess_RenderStub"),
    (0x002d_21c0, a_stats_man_ctor, "SSXStatsMan_ctor"),
    (0x002d_1d10, a_halo_draw_quad, "HaloModifier_DrawQuad"),
    (
        0x002d_1cf0,
        a_world_get_avalanche_matrix,
        "World_GetAvalancheMatrix",
    ),
    (
        0x002d_2948,
        a_stats_man_debug_printf,
        "SSXStatsMan_DebugPrintf",
    ),
    (
        0x002d_2988,
        a_stats_man_static_init_destroy,
        "SSXStatsMan_StaticInitDestroy",
    ),
    (
        0x002d_4060,
        a_stats_man_global_ctors,
        "SSXStatsMan_GlobalCtors",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, hold_live, put_vec};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// Gate and scripts of the fake callees (this file's own gate word).
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5e02_0001;
    /// What the faked allocator and the faked `Avalanche_GetObjectMatrix` answer.
    const ALLOC_ANSWER: u32 = DATA + 0x5004;
    const MATRIX_ANSWER: u32 = DATA + 0x5008;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`) with the
    /// game's image, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e00_0000 ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(ALLOC_ANSWER);
        answer(c, v);
    }

    fn fake_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(MATRIX_ANSWER);
        answer(c, v);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 2] =
            [(0x0031_7d70, fake_alloc), (0x002d_9c00, fake_matrix)];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    #[test]
    fn world_get_instances_man_boundary() {
        store_v0!(t, a_world_get_instances_man);
        run(t, 0x002d_1ce0, 50, &|c, r, _| {
            let (world, man) = (DATA + 0x100, DATA + 0x200);
            put32(c, WORLD_PTR, world);
            put32(c, world + WORLD_INSTANCES_MAN, man);
            put32(c, man + MAN_INSTANCES, r.next_u32());
        });
    }

    #[test]
    fn stats_man_ctor_boundary() {
        store_v0!(t, a_stats_man_ctor);
        run(t, 0x002d_21c0, 50, &|c, r, _| {
            let this = DATA + 0x100 + 16 * (r.next_u32() % 64);
            args(c, &[this]);
        });
    }

    /// No curtains, one to three; masks with no bit set, the first bit, other bits. A volume holds
    /// the sphere, or one of its planes cuts the sphere or leaves it behind; every eighth case has
    /// random bits.
    #[test]
    fn world_is_occluded_boundary() {
        store_v0!(t, a_world_is_occluded);
        run(t, 0x002d_2058, SEEDS, &|c, r, seed| {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .hw
                .vu0
                .fallback = Some(ssx3_vu::vu::vu0lib::run);
            let (world, mgr, inst, sphere) = (DATA, DATA + 0x100, DATA + 0x200, DATA + 0x3000);
            put32(c, WORLD_PTR, world);
            put32(c, world + WORLD_INSTANCES_MAN, mgr);
            put32(c, mgr + MAN_OCCLUSION, inst);
            let count = seed % 4;
            put32(c, inst + OCC_COUNT, count);
            let x = r.next_u32();
            put32(
                c,
                inst + OCC_MASK,
                pick(r, &[0, 1, 2, 4, 6, x & 0xf, x | 1]),
            );
            let random = seed % 8 == 7;
            let centre: [f32; 3] = std::array::from_fn(|_| pick(r, &[0, 100, 200]) as f32 - 100.0);
            let radius = 10.0;
            for i in 0..3u32 {
                let curtain = DATA + 0x1000 + 0x100 * i;
                put32(c, inst + OCC_INSTANCES + 8 * i, curtain);
                // Past the fifth plane: the volume holds the sphere.
                let short = r.next_u32() % 10;
                for k in 0..5u32 {
                    let axis = r.next_u32() as usize % 3;
                    let side = [-1.0, 1.0][r.next_u32() as usize % 2];
                    let distance = if k == short {
                        pick(r, &[0, 5, 15, 20]) as f32 - 10.0
                    } else {
                        radius + 1.0
                    };
                    let mut plane = [0.0, 0.0, 0.0, distance - side * centre[axis]];
                    plane[axis] = side;
                    let plane = plane.map(|x| if random { r.next_u32() } else { x.to_bits() });
                    put_vec(c, curtain + CURTAIN_PLANES + 0x10 * k, plane);
                }
            }
            let [x, y, z] = centre;
            let bits = [x, y, z, radius].map(|x| if random { r.next_u32() } else { x.to_bits() });
            put_vec(c, sphere, bits);
            hold_live::<OcclusionMan>(c, inst);
            args(c, &[sphere]);
        });
    }

    /// The faked allocator answers; the real constructor publishes the singleton.
    #[test]
    fn stats_man_create_boundary() {
        store_v0!(t, a_stats_man_create);
        run(t, 0x002d_2100, 60, &|c, r, _| {
            arm(c);
            put32(c, ALLOC_ANSWER, DATA + 0x4000 + 16 * (r.next_u32() % 64));
        });
    }

    #[test]
    fn stats_process_render_stub_boundary() {
        run(a_empty, 0x002d_21b8, 20, &|_, _, _| {});
    }

    #[test]
    fn stats_process_update_stub_boundary() {
        run(a_empty, 0x002d_21b0, 20, &|_, _, _| {});
    }

    /// Culled (a fake or the real `return 0` method for the visibility test), no spin and spin,
    /// modes 0..5 (1 and 4 draw the mirrored quad), a packet cursor at various alignments. The
    /// drawer's methods are fakes that log their arguments, `f12` and `f13` included.
    #[test]
    fn halo_draw_quad_boundary() {
        const RETURN_ZERO: u32 = 0x003a_5ab0;
        run(a_halo_draw_quad, 0x002d_1d10, 300, &|c, r, seed| {
            let (world, wvt, ctx, cvt, tex, pos) = (
                DATA + 0x10000,
                DATA + 0x14000,
                DATA + 0x18000,
                DATA + 0x1c000,
                DATA + 0x100,
                DATA + 0x200,
            );
            let cur = DATA + 0x2000 + 4 * (seed % 4);
            put32(c, WORLD_DRAWER_PTR, world);
            put32(c, world + CTX_DRAWER, wvt);
            c.bus.write16(wvt + 0x2d8, (r.next_u32() & 0x7c) as u16);
            put32(
                c,
                wvt + 0x2dc,
                if seed % 5 == 0 { FAKE } else { RETURN_ZERO },
            );
            put32(c, RENDER_CTX_PTR, ctx);
            fill(c, r, ctx + CTX_TEXTURES, 0x30);
            put32(c, ctx + CTX_PACKET, cur);
            put32(c, ctx + CTX_DRAWER, cvt);
            for (k, off) in [0x270u32, 0x278].into_iter().enumerate() {
                c.bus.write16(cvt + off, (r.next_u32() & 0x7c) as u16);
                put32(c, cvt + off + 4, FAKE + 0x10 * (k as u32 + 1));
            }
            fill(c, r, cur - 0x20, 0x20);
            fill(c, r, STATE_TEMPLATE, 6);
            fill(c, r, tex, 4);
            fill(c, r, pos, 4);
            put32(c, SPIN_SCALE, r.f32(1.0));
            args(c, &[pos, tex, (seed / 2) % 6]);
            c.f[12] = r.f32(50.0);
            c.f[13] = if seed % 3 == 0 { 0 } else { r.f32(6.0) };
        });
    }

    /// A variadic do-nothing: it answers its first argument whatever the others hold.
    #[test]
    fn stats_man_debug_printf_boundary() {
        store_v0!(t, a_stats_man_debug_printf);
        run(t, 0x002d_2948, 60, &|c, r, _| {
            let v = r.next_u32();
            args(c, &[v, r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Both guards (mode other than 0xffff; init zero) and the full path: every table store
    /// (the game's literal pool is in the image).
    #[test]
    fn stats_man_static_init_destroy_boundary() {
        run(
            a_stats_man_static_init_destroy,
            0x002d_2988,
            60,
            &|c, r, seed| {
                let init = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
                let mode = if seed % 7 == 0 {
                    r.next_u32()
                } else {
                    INIT_MODE
                };
                args(c, &[init, mode]);
            },
        );
    }

    /// The forwarder hands all four argument registers on (the matrix call is faked: it answers
    /// a value).
    #[test]
    fn world_get_avalanche_matrix_boundary() {
        store_v0!(t, a_world_get_avalanche_matrix);
        run(t, 0x002d_1cf0, 60, &|c, r, _| {
            arm(c);
            put32(c, MATRIX_ANSWER, DATA + 0x4000 + 16 * (r.next_u32() % 64));
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// The stub calls `SSXStatsMan_StaticInitDestroy(1, 0xffff)` (the real body runs on both
    /// sides).
    #[test]
    fn stats_man_global_ctors_boundary() {
        run(a_stats_man_global_ctors, 0x002d_4060, 40, &|_, _, _| {});
    }

    // The game's `gp`, as the fixtures' machine sets it.
    #[test]
    fn game_gp_is_the_constant() {
        assert_eq!(GP_ADDR, GAME_GP);
    }
}

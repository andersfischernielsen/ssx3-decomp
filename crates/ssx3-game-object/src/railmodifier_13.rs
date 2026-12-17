//! `railmodifier_13` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-13`): the replay-frame roller-modifier constructor and the
//! VRAM heap texture-block release.
//!
//! The roller modifier, its rigid-body/inverse-inertia blocks, its instance/tree-info words and
//! the VRAM heap's texture-block table stay in guest RAM at their original layouts and are reached
//! through the named offsets below. Calls into code that is still register-level (same-unit calls
//! included) stay `call_full` calls by address with whole 64-bit argument lanes, so the call logs
//! match the generated bodies'.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the caller; the old register-level bodies stay in `ssx3-game`):
//!
//! - `RollerModifier_ctor` (0x0035da70): legacy `Mat4_ToPosQuat` (0x0031b748) writes the 0x20-byte
//!   `tPose` (position quad at `frame+0x10`, quaternion at `frame+0x20`) and the body reads both
//!   back through the VU0 quaternion rotations to build the rigid-body pose. Frontier:
//!   `frame+0x10..frame+0x2f`.
//! - `RollerModifier_CollideWorld` (0x0035edc8): legacy `CollSphereTree_ctor` (0x003303f0) builds
//!   the 0x6c-byte stack collision tree at `frame+0x80..frame+0xeb` (passed on to legacy
//!   `Nash_FindClosestContact` and destroyed by legacy `CollSphereTree_dtor` 0x003304e8), and
//!   `Nash_FindClosestContact` (0x00336850) writes the 0x80-byte hit record at
//!   `frame+0x00..frame+0x7f`, which the body reads back into VU0 and passes to
//!   `RollerModifier_ResolveContact`. Frontier: `frame+0x00..frame+0xeb`.
//!
//! `RollerModifier_ctor_2` requests its pose through `RollerModifier_GetPose` (0x35e770), whose
//! installed typed owner (TYPED in `railmodifier`) always writes all 0x20 bytes of the pose
//! (position quad at `frame+0x10`, quaternion at `frame+0x20`). The output is a `with_frame`
//! scratch buffer at the old frame offset lent to that one call (accepted Rule 4 bridge).
//!
//! Floats: the scalar 0.5 halving of the nine inverse-inertia words runs on [`FpuF32`] (`mul.s`);
//! the pose-to-matrix VU0 `add`/`mul`/`madd`/`msub` sequence runs on [`VuF32`] lane by lane in the
//! old instruction order, with the rotation rows' w lanes zeroed by the old `vsub.w` and the raw
//! position quad stored as the fourth row. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers (apart from the pose scratch buffer), the old VU0/FPU register
//! leftovers, stale argument registers for callees that ignore them, and incidental void `v0`
//! leftovers. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const ROLLER_MODIFIER_MEMBER_CTOR_STUB: u32 = 0x0035_cfe8;
const SPHERE_TREE_CTOR: u32 = 0x0032_c508;
const ROLLER_MODIFIER_LOAD_BODY: u32 = 0x0035_da38;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_OBJECT_SECTION_DATA: u32 = 0x003a_6cd8;
const WORLD_GET_SPHERE_TREE_AT: u32 = 0x003a_6ce8;
const ROLLER_MODIFIER_COPY_MATRIX_BLOCK: u32 = 0x0032_7cc8;
const ROLLER_MODIFIER_GET_POSE: u32 = 0x0035_e770;
const SPHERE_TREE_SET_TRANSFORM: u32 = 0x0032_c648;
const ROLLER_MODIFIER_UPDATE_INERTIA: u32 = 0x0035_e248;
const ROLLER_MODIFIER_UPDATE_MOMENTUM: u32 = 0x0035_d288;
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004913F8` and `D_0048F080`: the two roller vtable pointers written around the member
/// constructor stub.
const ROLLER_VTABLE_CTOR: u32 = 0x0049_13f8;
const ROLLER_VTABLE: u32 = 0x0048_f080;

/// `RollerModifier` fields.
const ROLLER_VTABLE_FIELD: u32 = 0x00;
const ROLLER_STATE: u32 = 0x04;
const ROLLER_BODY: u32 = 0x30;
const ROLLER_TREE: u32 = 0xe0;
const ROLLER_INSTANCE: u32 = 0xd0;
const ROLLER_TREE_INFO: u32 = 0x178;
const ROLLER_TRANSFORM: u32 = 0x240;
const ROLLER_INV_MOI: u32 = 0x280;
const ROLLER_COM_OFFSET: u32 = 0x2b0;

/// `tPose`/`sRmXform` offsets.
const POSE_POS: u32 = 0x00;
const POSE_QUAT: u32 = 0x10;

/// Tree-info (`+0x178` pointer) fields read by the replay constructor.
const INFO_COM: u32 = 0x2c;
const INFO_INV_MOI: u32 = 0x5c;
const INFO_INV_MOI_WORDS: u32 = 9;

/// VRAM heap texture-block fields.
const HEAP_TEXTURE_BLOCKS: u32 = 0x23e8;
const TEXTURE_BLOCK_ID0: u32 = 0x30;
const TEXTURE_BLOCK_ID1: u32 = 0x34;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when the body unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// The VU0 `QuatToMtx` sequence of `RollerModifier_ctor_2`: rows 0..2 are the rotation of the
/// quaternion at `pose + 0x10` and row 3 is the raw position quad at `pose`.
fn roller_pose_matrix(c: &mut Cpu, pose: u32, out: u32) {
    let q = rdq(c, pose.wrapping_add(POSE_QUAT));
    let pos = rdq(c, pose.wrapping_add(POSE_POS));
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let cross = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + cross[2], one, sw[2]);
    let m12 = VuF32::madd(zero + cross[0], one, sw[0]);
    let m10 = VuF32::msub(zero + cross[2], one, sw[2]);
    let m02 = VuF32::msub(zero + cross[1], one, sw[1]);
    let m21 = VuF32::msub(zero + cross[0], one, sw[0]);
    let m20 = VuF32::madd(zero + cross[1], one, sw[1]);
    wrq(c, out.wrapping_add(0x30), pos);
    wrq(c, out, [m00, m01, m02, zero]);
    wrq(c, out.wrapping_add(0x10), [m10, m11, m12, zero]);
    wrq(c, out.wrapping_add(0x20), [m20, m21, m22, zero]);
}

// --- RollerModifier_ctor_2 (0x0035df70). -------------------------------------------------------

/// `RollerModifier* RollerModifier_ctor_2(RollerModifier* self, ReplayFrame* obj)` (0x35df70):
/// install the two vtables, construct the body and sphere tree, load the body from the replay
/// frame, call the frame's slots `+0x10` and `+0x18` (`v02` to read 0x28 bytes into `self+4` and
/// `v03` returning the instance stored at `self+0xd0`), fetch the mesh sphere tree through the
/// world instance/section helpers and copy it, copy the centre of mass and the halved inverse
/// inertia from the tree info, rebuild the transform from the pose, transform the sphere tree,
/// update the body inertia/momentum, and return the whole incoming `self`.
pub fn roller_modifier_ctor_2(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    const STREAM_V02_SLOT: u32 = 0x10;
    const STREAM_V03_SLOT: u32 = 0x18;
    const STATE_BYTES: u32 = 0x28;

    let this = this_full as u32;
    let obj = obj_full as u32;

    c.sw(
        this.wrapping_add(ROLLER_VTABLE_FIELD),
        ROLLER_VTABLE_CTOR as u64,
    );
    call_full(
        c,
        ROLLER_MODIFIER_MEMBER_CTOR_STUB,
        [
            sx(this.wrapping_add(ROLLER_BODY)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(ROLLER_VTABLE_FIELD), ROLLER_VTABLE as u64);
    call_full(
        c,
        SPHERE_TREE_CTOR,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_LOAD_BODY,
        [
            sx(this.wrapping_add(ROLLER_BODY)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // obj->v02(self + 0x04, 0x28): receiver is the frame object plus the slot delta.
    let vt = c.lw(obj) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_V02_SLOT));
    let target = c.lw(vt.wrapping_add(STREAM_V02_SLOT).wrapping_add(4)) as u32;
    let recv = sx(obj.wrapping_add(delta as u32));
    call_full(
        c,
        target,
        [
            recv,
            sx(this.wrapping_add(ROLLER_STATE)),
            STATE_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // obj->v03() -> instance pointer stored at self + 0xd0 (low word, reloaded sign-extended).
    let vt = c.lw(obj) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_V03_SLOT));
    let target = c.lw(vt.wrapping_add(STREAM_V03_SLOT).wrapping_add(4)) as u32;
    let recv = sx(obj.wrapping_add(delta as u32));
    let instance_ret = call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(ROLLER_INSTANCE), instance_ret);

    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let instance = c.lw(this.wrapping_add(ROLLER_INSTANCE));
    let section = call_full(
        c,
        WORLD_GET_OBJECT_SECTION_DATA,
        [world, instance, 0, 0, 0, 0, 0, 0],
    )?;
    let mesh_tree = call_full(c, WORLD_GET_SPHERE_TREE_AT, [section, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        ROLLER_MODIFIER_COPY_MATRIX_BLOCK,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            mesh_tree,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    with_frame(c, 0x80, |c, frame| -> R<()> {
        let info = c.lw(this.wrapping_add(ROLLER_TREE_INFO)) as u32;

        // COM offset quad: (info+0x2c, info+0x30, info+0x34, 0.0f).
        let com_x = rd32(c, info.wrapping_add(INFO_COM));
        let com_y = rd32(c, info.wrapping_add(INFO_COM + 4));
        let com_z = rd32(c, info.wrapping_add(INFO_COM + 8));
        wrq(
            c,
            this.wrapping_add(ROLLER_COM_OFFSET),
            [VuF32(com_x), VuF32(com_y), VuF32(com_z), VuF32::ZERO],
        );

        // 36-byte inverse-inertia record at info+0x5c, copied through four unaligned doubleword
        // loads and then one word, all loads before the stores as in the old body.
        let src = info.wrapping_add(INFO_INV_MOI);
        let w0 = Addr(src).read_u64_unaligned(c);
        let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
        let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
        let w3 = Addr(src.wrapping_add(24)).read_u64_unaligned(c);
        let last = rd32(c, src.wrapping_add(32));
        let dst = this.wrapping_add(ROLLER_INV_MOI);
        Addr(dst).write_u64_unaligned(c, w0);
        Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
        Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);
        Addr(dst.wrapping_add(24)).write_u64_unaligned(c, w3);
        c.bus.write32(dst.wrapping_add(32), last);

        // Halve the nine inverse-inertia floats (mul.s by 0.5).
        let half = FpuF32(0x3f00_0000);
        let mut scaled = [FpuF32::ZERO; INFO_INV_MOI_WORDS as usize];
        for i in 0..INFO_INV_MOI_WORDS {
            scaled[i as usize] = rdf(c, dst.wrapping_add(4 * i)) * half;
        }
        for i in 0..INFO_INV_MOI_WORDS {
            c.bus.write32(dst.wrapping_add(4 * i), scaled[i as usize].0);
        }

        // RollerModifier_GetPose(out = frame+0x10, self).
        call_full(
            c,
            ROLLER_MODIFIER_GET_POSE,
            [sx(frame.wrapping_add(0x10)), this_full, 0, 0, 0, 0, 0, 0],
        )?;
        let transform = this.wrapping_add(ROLLER_TRANSFORM);
        roller_pose_matrix(c, frame.wrapping_add(0x10), transform);

        // SphereTree_SetTransform(&self->SphTree, &self->Transform, 1.0f).
        c.f[12] = 0x3f80_0000;
        call_full(
            c,
            SPHERE_TREE_SET_TRANSFORM,
            [
                sx(this.wrapping_add(ROLLER_TREE)),
                sx(transform),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_INERTIA,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_MOMENTUM,
            [sx(this.wrapping_add(ROLLER_BODY)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })?;
    Ok(this_full)
}

// --- VramHeap_FreeTextureBlocks (0x00366e30). -------------------------------------------------

/// `void VramHeap_FreeTextureBlocks(VramHeap* heap, int index)` (0x366e30): the texture block in
/// slot `index` of the table at `heap+0x23e8` gives up its two sub-blocks (`+0x30`, `+0x34`);
/// every non-negative signed 32-bit id is freed with `VramHeap_FreeBlock(heap, id)`.
pub fn vram_heap_free_texture_blocks(c: &mut Cpu, heap_full: u64, index: u32) -> R<()> {
    let heap = heap_full as u32;
    let table = rd32(c, heap.wrapping_add(HEAP_TEXTURE_BLOCKS));
    let slot = table.wrapping_add(index.wrapping_shl(2));
    let block = rd32(c, slot);
    let id0 = c.lw(block.wrapping_add(TEXTURE_BLOCK_ID0));
    if (id0 as i64) >= 0 {
        call_full(c, VRAM_HEAP_FREE_BLOCK, [heap_full, id0, 0, 0, 0, 0, 0, 0])?;
    }
    let id1 = c.lw(block.wrapping_add(TEXTURE_BLOCK_ID1));
    if (id1 as i64) >= 0 {
        call_full(c, VRAM_HEAP_FREE_BLOCK, [heap_full, id1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_roller_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vram_heap_free_texture_blocks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_free_texture_blocks(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_df70,
        a_roller_modifier_ctor_2,
        "RollerModifier_ctor_2",
    ),
    (
        0x0036_6e30,
        a_vram_heap_free_texture_blocks,
        "VramHeap_FreeTextureBlocks",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `railmodifier-13`).
    const GATE: u32 = DATA + 0x2df0;
    const MAGIC: u32 = 0x5e22_0030;

    // Fixture range for this module: DATA + 0x2e0000 .. DATA + 0x2f0000.
    const FIX: u32 = DATA + 0x2e_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const CFG_SIZE: u32 = 0x100;
    const CFG_WORLD: u32 = 0x00;
    const CFG_SECTION: u32 = 0x08;
    const CFG_MESH: u32 = 0x10;
    const CFG_POSE: u32 = 0x20;

    const THIS: u32 = FIX + 0x1000;
    const STREAM: u32 = FIX + 0x2000;
    const VT: u32 = FIX + 0x2100;
    const BODY: u32 = FIX + 0x4000;
    const HEAP: u32 = FIX + 0x5000;
    const TABLE: u32 = FIX + 0x8000;
    const BLOCKS: u32 = FIX + 0x9000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(CFG_SIZE / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_member_ctor_stub s11 OVERRIDE_0035CFE8 f_0035cfe8__generated |c| {
            c.g[V0][0] = c.g[A0][0];
            c.pc = c.g[RA][0] as u32;
        };
        fake_sphere_tree_ctor s10 OVERRIDE_0032C508 f_0032c508__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_load_body s11 OVERRIDE_0035DA38 f_0035da38__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_instance s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_object_section_data s13 OVERRIDE_003A6CD8 f_003a6cd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SECTION);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_sphere_tree_at s13 OVERRIDE_003A6CE8 f_003a6ce8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MESH);
            c.pc = c.g[RA][0] as u32;
        };
        fake_copy_matrix_block s10 OVERRIDE_00327CC8 f_00327cc8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_pose s11 OVERRIDE_0035E770 f_0035e770__generated |c| {
            let dst = c.g[A0][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(CFG + CFG_POSE + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), w);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sphere_tree_set_transform s10 OVERRIDE_0032C648 f_0032c648__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_update_inertia s11 OVERRIDE_0035E248 f_0035e248__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_update_momentum s11 OVERRIDE_0035D288 f_0035d288__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_block s12 OVERRIDE_003663D8 f_003663d8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- RollerModifier_ctor_2. ----------------------------------------------------------------
    // Branches: straight-line body (no data branches; the post-call unwind checks are not taken
    // because the gated fakes always return). Both virtual slot deltas vary (0, positive,
    // negative, 0x7ffc, 0x8000) and the two slot targets are FAKE; whole 64-bit World_GetInstance
    // / World_GetObjectSectionData_2 / World_GetSphereTreeAt returned lanes include noncanonical
    // high halves and are forwarded; the pose scratch (position and quaternion) takes identity,
    // fixed, and edge-float values; the tree info carries edge COM and inverse-inertia words.

    pair!(
        old_roller_modifier_ctor_2,
        new_roller_modifier_ctor_2,
        ssx3_ee::s11::f_0035df70__generated,
        a_roller_modifier_ctor_2
    );

    #[test]
    fn roller_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_df70;
        fakes::boundary(
            old_roller_modifier_ctor_2,
            new_roller_modifier_ctor_2,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x2c0 / 4);
                fill(c, &mut r, BODY, 0x80 / 4);
                fill(c, &mut r, STREAM, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put32(c, THIS + ROLLER_TREE_INFO, BODY);
                for i in 0..3u32 {
                    put32(c, BODY + INFO_COM + 4 * i, r.edge_f32());
                }
                for i in 0..INFO_INV_MOI_WORDS {
                    put32(c, BODY + INFO_INV_MOI + 4 * i, r.edge_f32());
                }
                put32(c, STREAM, VT);
                let d1 = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                let d2 = match (seed / 5) % 4 {
                    0 => 0i16,
                    1 => -8,
                    2 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + 0x10, d1 as u16);
                c.bus.write32(VT + 0x14, fakes::FAKE);
                c.bus.write16(VT + 0x18, d2 as u16);
                c.bus.write32(VT + 0x1c, fakes::FAKE);
                put64(
                    c,
                    CFG + CFG_WORLD,
                    high_bits(&mut r, seed) | (FIX + 0x8000) as u64,
                );
                put64(
                    c,
                    CFG + CFG_SECTION,
                    high_bits(&mut r, seed + 1) | (FIX + 0x8100) as u64,
                );
                put64(
                    c,
                    CFG + CFG_MESH,
                    high_bits(&mut r, seed + 2) | (FIX + 0x8200) as u64,
                );
                match seed % 4 {
                    0 => {
                        let pose = [0u32, 0, 0, 0, 0, 0, 0, 0x3f80_0000];
                        for (i, v) in pose.into_iter().enumerate() {
                            put32(c, CFG + CFG_POSE + 4 * i as u32, v);
                        }
                    }
                    1 => {
                        let pose = [
                            0u32,
                            0x3f80_0000,
                            0xbf80_0000,
                            0,
                            0x3f00_0000,
                            0x3f00_0000,
                            0x3f00_0000,
                            0x3f00_0000,
                        ];
                        for (i, v) in pose.into_iter().enumerate() {
                            put32(c, CFG + CFG_POSE + 4 * i as u32, v);
                        }
                    }
                    _ => {
                        for i in 0..8u32 {
                            put32(c, CFG + CFG_POSE + 4 * i, r.edge_f32());
                        }
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- VramHeap_FreeTextureBlocks. -----------------------------------------------------------
    // Branches: both sub-block ids negative (no free calls), first only, second only, both
    // non-negative (free calls in slot order); ids include 0, 0x7fffffff, 0x80000000, -1 and
    // random signed words; the whole 64-bit heap lane and the sign-extended id lane are
    // forwarded; the index is low-word shifted over the table.

    fn pick_id(r: &mut Rng, mode: u32) -> u32 {
        match mode {
            0 => 0,
            1 => 0x7fff_ffff,
            2 => 0x8000_0000,
            3 => 0xffff_ffff,
            4 => r.next_u32() | 0x8000_0000,
            _ => r.next_u32() & 0x7fff_ffff,
        }
    }

    pair_void!(
        old_vram_heap_free_texture_blocks,
        new_vram_heap_free_texture_blocks,
        ssx3_ee::s12::f_00366e30__generated,
        a_vram_heap_free_texture_blocks
    );

    #[test]
    fn vram_heap_free_texture_blocks_boundary() {
        const ENTRY: u32 = 0x0036_6e30;
        fakes::boundary(
            old_vram_heap_free_texture_blocks,
            new_vram_heap_free_texture_blocks,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, HEAP, 0x2400 / 4);
                fill(c, &mut r, TABLE, 0x40 / 4);
                fill(c, &mut r, BLOCKS, (8 * 0x100) / 4);
                let idx = seed % 8;
                let blk = BLOCKS + 0x100 * idx;
                put32(c, TABLE + 4 * idx, blk);
                let id0 = pick_id(&mut r, (seed / 2) % 6);
                let id1 = pick_id(&mut r, (seed / 12) % 6);
                put32(c, blk + TEXTURE_BLOCK_ID0, id0);
                put32(c, blk + TEXTURE_BLOCK_ID1, id1);
                c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}

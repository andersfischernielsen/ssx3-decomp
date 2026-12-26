//! `animmodel` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-animmodel-1`): `RiderModel_BlendAnimPose`.
//!
//! The model header and its parts and part index are read typed (`ssx3_game_base::anim_model`,
//! the header once per call); the bones, layers, banks, clips and entries stay in guest RAM where
//! the register-level code still reads them, through the named offsets below. Calls into code that
//! is still register-level go through `gcall` by address (whole argument lanes including `t0`/
//! `t1`), so the call logs match the old body's. The prologue's three zeroing `memset` calls,
//! the group-split `memcpy` and the final rest-pose morph zeroing are Rust values/stores and
//! are mapped out of the boundary call log.
//!
//! The only guest scratch is the old 0x4e00-byte frame's three out-buffers (`chan` at
//! `frame+0x20`, `remap` at `frame+0x220`, `data` at `frame+0x420`), which
//! `AnimDataBase_SampleChannel` (0x311318) writes through its output pointer and this function
//! reads back. The frame is lowered by the old size at the same offsets so the callee sees the
//! same pointers (and so an undersized write leaves the same stale bytes).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] and VU0 macro arithmetic through [`VuF32`],
//! in the old instruction order; the spherical-to-quaternion completion is the same VU0/MMI
//! sequence as the single-bone sampler (`quat_lane`/`quat_from_vector_part`).
//!
//! Not reproduced on purpose: cycle charges, event delivery at loop back edges, saved
//! registers/stack frames (apart from the callee out-buffer frame), VU0/FPU register leftovers,
//! and stale argument registers of callees that ignore them. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneChannelIndex, BonePose, PoseEntry};
use ssx3_game_base::anim::{read_database, read_source};
use ssx3_game_base::anim_model::{ModelPart, part_slot, read_model, read_record};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions called by address. --------------------------------------------------------

/// `AnimDataBase_SampleChannel(db, out, anim, channel, first, max)` (`0x0031_1318`,
/// `cAdfDataSource_getFramePartData`).
const SAMPLE_CHANNEL: u32 = 0x0031_1318;
/// `EA_MemSet` (`0x003e_6448`) and `EA_MemCopy` (`0x003e_6574`), folded natively; the boundary
/// fixture maps their old call records out.
#[cfg(test)]
const MEM_FILL: u32 = 0x003e_6448;
#[cfg(test)]
const MEM_COPY: u32 = 0x003e_6574;

// --- Guest data and layouts. --------------------------------------------------------------------

/// A bone info record (`boneNames[i]`, 0x50 bytes).
const BI_SIZE: u32 = 0x50;
const BI_PARENT: u32 = 0x10;
const BI_FLAGS: u32 = 0x14;
const BI_ALT_SLOT: u32 = 0x16;
const BI_SWIZZLE: u32 = 0x18;
#[cfg(test)]
#[cfg(test)]
const BI_POS: u32 = 0x20;
#[cfg(test)]
#[cfg(test)]
const BI_ROT: u32 = 0x30;
const BI_SCALE: u32 = 0x40;

/// An animation layer (`sAnimLayer`, 0x50 bytes).
const L_SIZE: u32 = 0x50;
#[cfg(test)]
#[cfg(test)]
const L_ID: u32 = 0x00;
const L_PRIORITY: u32 = 0x08;
const L_WEIGHT: u32 = 0x0c;
const L_MASK: u32 = 0x10;
const L_XF_POS: u32 = 0x20;
const L_XF_ROT: u32 = 0x30;
const L_REMAP: u32 = 0x40;

/// A clip (`sAnimClip`, 0x14 bytes) and entry (`sAnimEntry`, 8 bytes) of a bank (an
/// `AdfDataSource`, read typed).
const CLIP_SIZE: u32 = 0x14;
const CLIP_FIRST_ENTRY: u32 = 0x04;
const CLIP_NUM_CHANNELS: u32 = 0x08;
const CLIP_STRIDE: u32 = 0x0a;
const ENTRY_PART: u32 = 0x04;

/// The origin subtracted by the layer transform (`t4vect_Origin`, `0x500000 - 0xed0`).
const ORIGIN: u32 = 0x004f_f130;

/// The `.sdata` constants the old body loads relative to `gp` (`gp - 0x323c`, `gp - 0x3238`).
const WEIGHT_LOW: FpuF32 = FpuF32(0x3cf5_c28f); // 0.03
const WEIGHT_HIGH: FpuF32 = FpuF32(0x3f78_51ec); // 0.97

const MAX_LAYERS: usize = 64;
const MAX_GROUPS: usize = 64;
const MAX_BONES: usize = 64;
const MAX_MORPHS: usize = 8;

/// The old frame size and the three callee out-buffer offsets inside it.
const FRAME_SIZE: u32 = 0x4e00;
const CHAN_OFF: u32 = 0x20;
const REMAP_OFF: u32 = 0x220;
const DATA_OFF: u32 = 0x420;

const ENTRY: u32 = 0x0030_f2b0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd_i32(c: &mut Cpu, a: u32) -> i32 {
    c.lw(a) as i32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn rd_v4(c: &mut Cpu, a: u32) -> V4 {
    [
        VuF32(rd32(c, a)),
        VuF32(rd32(c, a.wrapping_add(4))),
        VuF32(rd32(c, a.wrapping_add(8))),
        VuF32(rd32(c, a.wrapping_add(12))),
    ]
}

/// `sp` lowered by `bytes`; restored only on normal return, as the old prologue/epilogue left it
/// lowered when a callee unwound.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// The first half of the VU0 outer product (`OPMULA.xyz`).
fn opmula(a: V4, b: V4) -> [VuF32; 3] {
    [a[1] * b[2], a[2] * b[0], a[0] * b[1]]
}

/// The second half (`OPMSUB.xyz`).
fn opmsub(acc: [VuF32; 3], a: V4, b: V4) -> [VuF32; 3] {
    [
        VuF32::msub(acc[0], a[1], b[2]),
        VuF32::msub(acc[1], a[2], b[0]),
        VuF32::msub(acc[2], a[0], b[1]),
    ]
}

/// The vector `v` rotated by `q` through two cross products and the accumulator, `w = 0`.
fn rotate_by_quat(q: V4, v: V4) -> V4 {
    let c6 = opmsub(opmula(q, v), v, q);
    let c6l = [c6[0], c6[1], c6[2], VuF32::ZERO];
    let c7 = opmsub(opmula(q, c6l), c6l, q);
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * one;
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c7[i], one);
        out[i] = VuF32::madd(acc, c7[i], one);
    }
    out
}

/// The quaternion product `a * b`.
fn quat_mul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = opmsub(opmula(a, b), b, a);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// `d = d * 1 - d * t + v * t` on all four lanes (VU `MULA`/`MSUBA`/`MADD`).
fn lerp4(d: V4, v: V4, t: VuF32) -> V4 {
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..4 {
        let acc = d[i] * one;
        let acc = VuF32::msub(acc, d[i], t);
        out[i] = VuF32::madd(acc, v[i], t);
    }
    out
}

/// `d = normalize(d * (1 - t) + v' * t)`, `v'` sign-flipped when `dot(d, v)` is negative.
fn nlerp4(d: V4, v: V4, t: VuF32) -> V4 {
    let one = VuF32::ONE;
    let prod = [d[0] * v[0], d[1] * v[1], d[2] * v[2], d[3] * v[3]];
    let acc = prod[0] + prod[1];
    let acc = VuF32::madd(acc, one, prod[2]);
    let dot = VuF32::madd(acc, one, prod[3]);
    let mask = dot.0 & 0x8000_0000;
    let vv = [
        VuF32(v[0].0 ^ mask),
        VuF32(v[1].0 ^ mask),
        VuF32(v[2].0 ^ mask),
        VuF32(v[3].0 ^ mask),
    ];
    let mut mix = [VuF32::ZERO; 4];
    for i in 0..4 {
        let acc = d[i] * one;
        let acc = VuF32::msub(acc, d[i], t);
        mix[i] = VuF32::madd(acc, vv[i], t);
    }
    let p = [
        mix[0] * mix[0],
        mix[1] * mix[1],
        mix[2] * mix[2],
        mix[3] * mix[3],
    ];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, one, p[2]);
    let len2 = VuF32::madd(acc, one, p[3]);
    let q = VuF32::rsqrt(one, len2);
    [mix[0] * q, mix[1] * q, mix[2] * q, mix[3] * q]
}

/// The point/direction transform by a layer: directions (`w == 0`) are only rotated; points are
/// rotated about the origin and moved by the layer position.
fn transform_xf(c: &mut Cpu, layer: u32, p: V4) -> V4 {
    let rot = rd_v4(c, layer.wrapping_add(L_XF_ROT));
    if FpuF32(p[3].0).eq_s(FpuF32::ZERO) {
        rotate_by_quat(rot, p)
    } else {
        let origin = rd_v4(c, ORIGIN);
        let d = [
            p[0] - origin[0],
            p[1] - origin[1],
            p[2] - origin[2],
            p[3] - origin[3],
        ];
        let r = rotate_by_quat(rot, d);
        let pos = rd_v4(c, layer.wrapping_add(L_XF_POS));
        [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2], r[3] + pos[3]]
    }
}

/// One lane of the spherical-to-quaternion completion: the `(A, B)` pair the VU0/MMI sequence
/// builds from sampled component `v`. `A` is `+-t` and `B` is `+-sqrt(1 - t^2)` with
/// `t = (r - 1) * (r - 2)`.
fn quat_lane(v: u32) -> (u32, u32) {
    let vv = VuF32(v);
    let one = VuF32::ONE;
    let zero = VuF32::ZERO;
    let two = vv + VuF32(v & float::ABS);
    let below = if two.0 == 0 { u32::MAX } else { 0 };
    let m4 = float::to_fixed(v, 0).wrapping_add(below);
    let h = VuF32(float::from_fixed((m4 as i32) >> 1, 0));
    let g2 = 1u32.wrapping_add(m4);
    let s4 = m4 << 30;
    let eq = if s4 == 0 { u32::MAX } else { 0 };
    let gt = if (s4 as i32) > 0 { u32::MAX } else { 0 };
    let mask_a = gt | eq;
    let r = VuF32::msub(vv - h, h, one);
    let s5 = VuF32::msub(r - one, one, one);
    let s2 = g2 << 30;
    let t = s5 * r;
    let nt = zero - t;
    let u = VuF32::madd(nt * t, one, one);
    let a = (nt.0 & mask_a) | (t.0 & !mask_a);
    let root = FpuF32(u.0).sqrt().0;
    let eq2 = if s2 == 0 { u32::MAX } else { 0 };
    let gt2 = if (s2 as i32) > 0 { u32::MAX } else { 0 };
    let mask_b = eq2 | gt2;
    let neg = (zero - VuF32(root)).0;
    let b = (root & mask_b) | (neg & !mask_b);
    (a, b)
}

/// The unit quaternion of a sampled vector part `(x, y, z)`.
fn quat_from_vector_part(v: [u32; 3]) -> V4 {
    let (ax, bx) = quat_lane(v[0]);
    let (ay, by) = quat_lane(v[1]);
    let (az, bz) = quat_lane(v[2]);
    let axy = FpuF32(ax) * FpuF32(ay);
    let q = [
        FpuF32(bx),
        axy * FpuF32(bz),
        FpuF32(ax) * FpuF32(by),
        axy * FpuF32(az),
    ];
    [VuF32(q[0].0), VuF32(q[1].0), VuF32(q[2].0), VuF32(q[3].0)]
}

/// The remap swizzle component `k` of `q`: `q[k]` for `k < 4`, `-q[k - 4]` for `k >= 4`.
fn swizzle_lane(c: &mut Cpu, q: V4, k: u8) -> VuF32 {
    if k < 4 {
        q[k as usize]
    } else if k < 8 {
        VuF32(q[(k - 4) as usize].0 ^ 0x8000_0000)
    } else {
        (c.hooks.fatal)(
            c,
            ENTRY,
            "RiderModel_BlendAnimPose: swizzle component outside 0..7",
        );
        VuF32::ZERO
    }
}

/// The bank pointer of a layer's clip: `banks[(u8)layer->id]`.
/// The model header fields the blend reads, taken once per call (nothing the blend calls writes
/// them).
struct Header {
    num_parts: i32,
    parts: u32,
    num_bones: i32,
    max_part_index: i32,
    part_index: u32,
    bone_channel: u32,
    local_pos: u32,
    local_rot: u32,
    morph_values: u32,
    mask: u64,
    min_mask: u64,
}

impl Header {
    fn read(c: &mut Cpu, model: u32) -> Header {
        read_model(c, model, |m| Header {
            num_parts: m.num_parts,
            parts: m.parts,
            num_bones: m.num_bones,
            max_part_index: m.max_part_index,
            part_index: m.part_index,
            bone_channel: m.bone_channel_index,
            local_pos: m.local_pos,
            local_rot: m.local_rot,
            morph_values: m.morph_channels,
            mask: m.mask,
            min_mask: m.anim_min_parts_mask,
        })
    }
}

/// The fields of one model part the blend reads.
#[derive(Clone, Copy)]
struct PartView {
    first_bone: i32,
    morph_offset: i32,
    morph_index: i32,
    mask: u64,
    bone_names: u32,
    morph_targ_info: u32,
    num_bones: i32,
    num_morph_targs: i32,
}

/// Part record `i` of the model's parts; `None` when the parts pointer is in no live block or `i`
/// is past it (the caller halts).
fn part_view(c: &mut Cpu, h: &Header, i: u32) -> Option<PartView> {
    read_record(c, h.parts, i, |p: &ModelPart| PartView {
        first_bone: p.first_bone,
        morph_offset: p.morph_offset,
        morph_index: p.morph_index,
        mask: p.mask,
        bone_names: p.bone_names,
        morph_targ_info: p.morph_targ_info,
        num_bones: p.num_bones,
        num_morph_targs: p.num_morph_targs,
    })
}

/// The part numbered `part` (`partIndex`, then `parts`): `Ok(None)` past `maxPartIndex` or with a
/// negative index, `Err` when an array is in no live block (the caller halts).
fn part_by_number(c: &mut Cpu, h: &Header, part: u32) -> Result<Option<PartView>, ()> {
    if (h.max_part_index as i64) < (part as i64) {
        return Ok(None);
    }
    let idx = part_slot(c, h.part_index, part).ok_or(())?;
    if idx < 0 {
        return Ok(None);
    }
    part_view(c, h, idx as u32).map(Some).ok_or(())
}

fn bank_of(c: &mut Cpu, banks: u32, layer: u32) -> u32 {
    let idx = rd32(c, layer) & 0xff;
    bank_at(c, banks, idx)
}

/// `database->DataSources[idx]` (`idx` is a byte: 255 reads the word past the table raw).
fn bank_at(c: &mut Cpu, banks: u32, idx: u32) -> u32 {
    match idx {
        0..=254 => read_database(c, banks, |d| d.data_sources[idx as usize]),
        _ => rd32(c, banks.wrapping_add(idx.wrapping_shl(2))),
    }
}

/// The bank's clip headers (`AdfDataSource::anims`).
fn bank_clips(c: &mut Cpu, bank: u32) -> u32 {
    read_source(c, bank, |s| s.anims)
}

/// The bank's chunk descriptors (`AdfDataSource::chunks`).
fn bank_entries(c: &mut Cpu, bank: u32) -> u32 {
    read_source(c, bank, |s| s.chunks)
}

#[derive(Clone)]
struct Group {
    mask: u64,
    w: [FpuF32; MAX_LAYERS],
    acc: FpuF32,
    sum: FpuF32,
}

impl Default for Group {
    fn default() -> Self {
        Group {
            mask: 0,
            w: [FpuF32::ZERO; MAX_LAYERS],
            acc: FpuF32::ZERO,
            sum: FpuF32::ZERO,
        }
    }
}

/// The model's two local pose arrays (`localPos`, `localRot`), copied once per call and stored
/// back when the blend ends (nothing else reads them meanwhile). A `None` array is a pointer in
/// no live block: using it halts.
struct LocalPose {
    pos_ptr: u32,
    rot_ptr: u32,
    pos: Option<BonePose>,
    rot: Option<BonePose>,
}

fn v4_of(e: &PoseEntry) -> V4 {
    [VuF32(e[0]), VuF32(e[1]), VuF32(e[2]), VuF32(e[3])]
}

fn entry_of(v: V4) -> PoseEntry {
    [v[0].0, v[1].0, v[2].0, v[3].0]
}

impl LocalPose {
    fn take(c: &mut Cpu, pos_ptr: u32, rot_ptr: u32) -> LocalPose {
        LocalPose {
            pos_ptr,
            rot_ptr,
            pos: c.read_array::<BonePose, _>(pos_ptr, |t| t.clone()),
            rot: c.read_array::<BonePose, _>(rot_ptr, |t| t.clone()),
        }
    }

    /// Bone `b`'s local position / rotation; `None` past the block (the caller halts).
    fn pos_at(&mut self, b: i32) -> Option<&mut PoseEntry> {
        self.pos.as_mut()?.get_mut(b as u32)
    }

    fn rot_at(&mut self, b: i32) -> Option<&mut PoseEntry> {
        self.rot.as_mut()?.get_mut(b as u32)
    }

    fn store(self, c: &mut Cpu) {
        for (ptr, arr) in [(self.pos_ptr, self.pos), (self.rot_ptr, self.rot)] {
            if let (Some(arr), Some(live)) = (arr, c.array::<BonePose>(ptr)) {
                *live = arr;
            }
        }
    }
}

/// The model's bone channel offsets, copied once per call (the array is not written while the
/// pose is blended): `None` when `addr` is in no live block.
fn bone_channels<'a>(
    c: &mut Cpu,
    cache: &'a mut Option<(u32, BoneChannelIndex)>,
    addr: u32,
) -> Option<&'a BoneChannelIndex> {
    if cache.as_ref().map(|(a, _)| *a) != Some(addr) {
        let v = c.read_array::<BoneChannelIndex, _>(addr, |t| t.clone())?;
        *cache = Some((addr, v));
    }
    cache.as_ref().map(|(_, v)| v)
}

/// `void RiderModel_BlendAnimPose(cAnimModel* model, int nLayers, sAnimLayer* layers, int
/// useMask2)` (`0x30f2b0`): blend the layers into the model's local poses (groups by bone mask,
/// priority blend passes, morph sampling and bone sampling through `0x311318`), then fill the
/// undriven bones with their rest pose and zero undriven morph targets.
pub fn rider_model_blend_anim_pose(
    c: &mut Cpu,
    model: u32,
    n_layers: u32,
    layers: u32,
    use_mask2: u32,
) -> R<()> {
    let n_i = n_layers as i32;
    if n_i > MAX_LAYERS as i32 {
        (c.hooks.fatal)(
            c,
            ENTRY,
            "RiderModel_BlendAnimPose: too many animation layers",
        );
        return Ok(());
    }
    with_frame(c, FRAME_SIZE, |c, frame| {
        blend_impl(c, frame, model, n_i, layers, use_mask2)
    })
}

fn blend_impl(
    c: &mut Cpu,
    frame: u32,
    model: u32,
    n_layers: i32,
    layers: u32,
    use_mask2: u32,
) -> R<()> {
    let h = Header::read(c, model);
    let mut lp = LocalPose::take(c, h.local_pos, h.local_rot);
    let r = blend_body(c, frame, &h, n_layers, layers, use_mask2, &mut lp);
    lp.store(c);
    r
}

fn blend_body(
    c: &mut Cpu,
    frame: u32,
    h: &Header,
    n_layers: i32,
    layers: u32,
    use_mask2: u32,
    lp: &mut LocalPose,
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let banks = rd32(c, gp.wrapping_add(0x0d08));
    let mut pri = rd_i32(c, layers.wrapping_add(L_PRIORITY));

    let mut groups: Vec<Group> = Vec::with_capacity(MAX_GROUPS);
    groups.push(Group {
        mask: u64::MAX,
        ..Default::default()
    });
    let mut bci_cache: Option<(u32, BoneChannelIndex)> = None;
    let mut rot_done = [false; MAX_BONES];
    let mut pos_done = [false; MAX_BONES];
    let mut chan_done = [false; MAX_MORPHS];

    // --- Phase 1: build the mask groups and per-layer weights. ---------------------------------
    if n_layers > 0 {
        let count = n_layers as u32;
        let mut i = 0u32;
        while i < count {
            let layer = layers.wrapping_add(i.wrapping_mul(L_SIZE));
            let weight = rd_fpu(c, layer.wrapping_add(L_WEIGHT));
            if weight.lt(WEIGHT_LOW) {
                let slot = i as usize;
                for g in groups.iter_mut() {
                    g.w[slot] = FpuF32::ZERO;
                }
            } else {
                let priority = rd_i32(c, layer.wrapping_add(L_PRIORITY));
                if priority < pri {
                    for g in groups.iter_mut() {
                        let one = FpuF32::ONE;
                        let acc = g.acc;
                        let f1 = (one - acc) * g.sum;
                        let mut acc2 = acc + f1;
                        if one.lt(acc2) {
                            acc2 = one;
                        }
                        g.acc = acc2;
                        g.sum = FpuF32::ZERO;
                    }
                    pri = priority;
                }

                let id = rd32(c, layer);
                let bank_idx = id & 0xff;
                let clip_idx = id >> 8;
                let bank_ptr = bank_at(c, banks, bank_idx);
                let clips_ptr = bank_clips(c, bank_ptr);
                let clip_ptr = clips_ptr.wrapping_add(clip_idx.wrapping_mul(CLIP_SIZE));
                let num_channels = c.lhu(clip_ptr.wrapping_add(CLIP_NUM_CHANNELS)) as u32;
                let mut m = 0u64;
                if num_channels != 0 {
                    let entries = bank_entries(c, bank_ptr);
                    let first_entry = rd32(c, clip_ptr.wrapping_add(CLIP_FIRST_ENTRY));
                    let stride = c.lhu(clip_ptr.wrapping_add(CLIP_STRIDE)) as u32;
                    let mut entry = entries
                        .wrapping_add(4)
                        .wrapping_add(first_entry.wrapping_shl(3));
                    let step = stride.wrapping_shl(3);
                    let mut k = 0u32;
                    while k < num_channels {
                        let part = c.lbu(entry) as u32;
                        match part_by_number(c, h, part) {
                            Ok(Some(pv)) => m |= pv.mask,
                            Ok(None) => {}
                            Err(()) => {
                                (c.hooks.fatal)(
                                    c,
                                    ENTRY,
                                    "RiderModel_BlendAnimPose: part past its block",
                                );
                                return Ok(());
                            }
                        }
                        entry = entry.wrapping_add(step);
                        k = k.wrapping_add(1);
                    }
                }
                m &= h.mask;
                m &= c.ld(layer.wrapping_add(L_MASK));
                if use_mask2 != 0 {
                    m &= h.min_mask;
                }

                let ng = groups.len();
                let slot = i as usize;
                for g_idx in 0..ng {
                    let gm = groups[g_idx].mask;
                    let in_mask = gm & m;
                    let out_mask = gm & !m;
                    if in_mask == 0 {
                        groups[g_idx].mask = out_mask;
                        groups[g_idx].w[slot] = FpuF32::ZERO;
                    } else {
                        if out_mask != 0 {
                            if groups.len() >= MAX_GROUPS {
                                (c.hooks.fatal)(
                                    c,
                                    ENTRY,
                                    "RiderModel_BlendAnimPose: too many groups",
                                );
                                return Ok(());
                            }
                            let mut newg = Group {
                                mask: out_mask,
                                acc: groups[g_idx].acc,
                                sum: groups[g_idx].sum,
                                ..Default::default()
                            };
                            if i != 0 {
                                let n = i as usize;
                                newg.w[..n].copy_from_slice(&groups[g_idx].w[..n]);
                            }
                            newg.w[slot] = FpuF32::ZERO;
                            groups.push(newg);
                        }
                        let one = FpuF32::ONE;
                        let g = &mut groups[g_idx];
                        g.mask = in_mask;
                        let acc = g.acc;
                        let sum2 = g.sum + weight;
                        let f0 = (one - acc) * weight;
                        let f1 = f0.div(sum2);
                        g.sum = sum2;
                        let f = if f1.lt(WEIGHT_LOW) {
                            FpuF32::ZERO
                        } else if WEIGHT_HIGH.le(f1) {
                            one
                        } else {
                            f1
                        };
                        g.w[slot] = f;
                    }
                }
            }
            i = i.wrapping_add(1);
        }
    }

    // --- Phase 2: apply each group's weighted layers. ------------------------------------------
    let data_buf = frame.wrapping_add(DATA_OFF);
    let remap_buf = frame.wrapping_add(REMAP_OFF);
    let chan_buf = frame.wrapping_add(CHAN_OFF);
    let n_groups = groups.len();
    if n_layers > 0 {
        let count = n_layers as u32;
        let mut g_idx = 0usize;
        while g_idx < n_groups {
            let mut i = 0u32;
            while i < count {
                let weight = groups[g_idx].w[i as usize];
                if !weight.eq_s(FpuF32::ZERO) {
                    let layer = layers.wrapping_add(i.wrapping_mul(L_SIZE));
                    let clip_id = rd32(c, layer);
                    let bank_idx = clip_id & 0xff;
                    let clip_idx = clip_id >> 8;
                    let bank_ptr = bank_at(c, banks, bank_idx);
                    let clips_ptr = bank_clips(c, bank_ptr);
                    let clip_ptr = clips_ptr.wrapping_add(clip_idx.wrapping_mul(CLIP_SIZE));
                    let num_channels = c.lhu(clip_ptr.wrapping_add(CLIP_NUM_CHANNELS)) as u32;
                    let mut k = 0u32;
                    while k < num_channels {
                        let id = rd32(c, layer);
                        let bank_idx = id & 0xff;
                        let clip_idx = id >> 8;
                        let bank_ptr = bank_at(c, banks, bank_idx);
                        let clips_ptr = bank_clips(c, bank_ptr);
                        let entries_ptr = bank_entries(c, bank_ptr);
                        let clip_ptr = clips_ptr.wrapping_add(clip_idx.wrapping_mul(CLIP_SIZE));
                        let stride = c.lhu(clip_ptr.wrapping_add(CLIP_STRIDE)) as u32;
                        let first_entry = rd32(c, clip_ptr.wrapping_add(CLIP_FIRST_ENTRY));
                        let entry_index = first_entry.wrapping_add(k.wrapping_mul(stride));
                        let entry = entries_ptr.wrapping_add(entry_index.wrapping_shl(3));
                        let part_id = c.lbu(entry.wrapping_add(ENTRY_PART)) as u32;
                        let Ok(found) = part_by_number(c, h, part_id) else {
                            (c.hooks.fatal)(
                                c,
                                ENTRY,
                                "RiderModel_BlendAnimPose: part past its block",
                            );
                            return Ok(());
                        };
                        {
                            if let Some(pv) = found {
                                let gm = groups[g_idx].mask;
                                let pm = pv.mask;
                                if (pm & gm) != 0 {
                                    // Morph channels.
                                    let cnt = pv.num_morph_targs;
                                    let morph_idx = pv.morph_index;
                                    let mut morph_active = false;
                                    if cnt != 0 {
                                        let model_bones = h.num_bones;
                                        let shift = ((model_bones as u32)
                                            .wrapping_add(morph_idx as u32))
                                            & 63;
                                        if ((gm >> shift) & 1) != 0 {
                                            morph_active = true;
                                        }
                                    }
                                    if morph_active {
                                        let w_one = weight.eq_s(FpuF32::ONE);
                                        let off = pv.morph_offset;
                                        let s4 = (off as u32).wrapping_shl(2);
                                        let dst = if w_one {
                                            h.morph_values.wrapping_add(s4)
                                        } else {
                                            chan_buf.wrapping_add(s4)
                                        };
                                        let remap = rd_i32(c, layer.wrapping_add(L_REMAP));
                                        if remap != 0 {
                                            let bp = bank_of(c, banks, layer);
                                            let _ = gcall(
                                                c,
                                                SAMPLE_CHANNEL,
                                                [bp, remap_buf, layer, k, 0, cnt as u32],
                                            )?;
                                            if cnt > 0 {
                                                let mut j = 0u32;
                                                while j < cnt as u32 {
                                                    let targ_info = pv.morph_targ_info;
                                                    let m_idx = rd_i32(
                                                        c,
                                                        targ_info.wrapping_add(j.wrapping_shl(2)),
                                                    );
                                                    let val = rd32(
                                                        c,
                                                        remap_buf.wrapping_add(
                                                            (m_idx as u32).wrapping_shl(2),
                                                        ),
                                                    );
                                                    wr32(
                                                        c,
                                                        dst.wrapping_add(j.wrapping_shl(2)),
                                                        val,
                                                    );
                                                    j = j.wrapping_add(1);
                                                }
                                            }
                                        } else {
                                            let bp = bank_of(c, banks, layer);
                                            let _ = gcall(
                                                c,
                                                SAMPLE_CHANNEL,
                                                [bp, dst, layer, k, 0, cnt as u32],
                                            )?;
                                        }
                                        if w_one {
                                            if morph_idx < 0 || (morph_idx as usize) >= MAX_MORPHS {
                                                (c.hooks.fatal)(
                                                    c,
                                                    ENTRY,
                                                    "RiderModel_BlendAnimPose: morph index",
                                                );
                                                return Ok(());
                                            }
                                            chan_done[morph_idx as usize] = true;
                                        } else if cnt > 0 {
                                            let iw = FpuF32::ONE - weight;
                                            let dbase = h.morph_values.wrapping_add(s4);
                                            let mut j = 0u32;
                                            while j < cnt as u32 {
                                                let d_addr = dbase.wrapping_add(j.wrapping_shl(2));
                                                let v_addr = dst.wrapping_add(j.wrapping_shl(2));
                                                let d = rd_fpu(c, d_addr);
                                                let v = rd_fpu(c, v_addr);
                                                let out = (iw * d) + (weight * v);
                                                wr32(c, d_addr, out.0);
                                                j = j.wrapping_add(1);
                                            }
                                        }
                                    }

                                    // Bone channels.
                                    if pv.num_bones > 0 {
                                        let bp = bank_of(c, banks, layer);
                                        let _ = gcall(
                                            c,
                                            SAMPLE_CHANNEL,
                                            [bp, data_buf, layer, k, 0, 0x80],
                                        )?;
                                    }
                                    let first_bone = pv.first_bone;
                                    let mut info_ptr = pv.bone_names;
                                    let end = first_bone.wrapping_add(pv.num_bones);
                                    let mut b = first_bone;
                                    while (b as i64) < (end as i64) {
                                        let gm = groups[g_idx].mask;
                                        if ((gm >> ((b as u32) & 63)) & 1) != 0 {
                                            let remap = rd_i32(c, layer.wrapping_add(L_REMAP));
                                            let bci = h.bone_channel;
                                            let idx = if remap != 0 {
                                                let slot = c.lh(info_ptr.wrapping_add(BI_ALT_SLOT))
                                                    as i16
                                                    as i32;
                                                (slot as u32).wrapping_add(first_bone as u32)
                                            } else {
                                                b as u32
                                            };
                                            let Some(view) = bone_channels(c, &mut bci_cache, bci)
                                            else {
                                                (c.hooks.fatal)(
                                                    c,
                                                    ENTRY,
                                                    "RiderModel_BlendAnimPose: no bone channel offsets block",
                                                );
                                                return Ok(());
                                            };
                                            let (Some(raw), Some(base_c)) =
                                                (view.get(idx), view.get(first_bone as u32))
                                            else {
                                                (c.hooks.fatal)(
                                                    c,
                                                    ENTRY,
                                                    "RiderModel_BlendAnimPose: bone channel offset past its block",
                                                );
                                                return Ok(());
                                            };
                                            let mut chan = raw.wrapping_sub(base_c);
                                            let flags =
                                                c.lhu(info_ptr.wrapping_add(BI_FLAGS)) as u32;

                                            if (flags & 1) != 0 {
                                                let data0 = rd32(
                                                    c,
                                                    data_buf.wrapping_add(chan.wrapping_shl(2)),
                                                );
                                                let mut pos = [VuF32::ZERO; 4];
                                                let data1 = rd32(
                                                    c,
                                                    data_buf.wrapping_add(
                                                        chan.wrapping_add(1).wrapping_shl(2),
                                                    ),
                                                );
                                                pos[0] = VuF32(data0);
                                                let data2 = rd32(
                                                    c,
                                                    data_buf.wrapping_add(
                                                        chan.wrapping_add(2).wrapping_shl(2),
                                                    ),
                                                );
                                                pos[1] = VuF32(data1);
                                                pos[2] = VuF32(data2);
                                                pos[3] = VuF32::ONE;
                                                chan = chan.wrapping_add(3);
                                                let remap_pos =
                                                    rd_i32(c, layer.wrapping_add(L_REMAP));
                                                if remap_pos != 0 {
                                                    let sx =
                                                        rd_fpu(c, info_ptr.wrapping_add(BI_SCALE));
                                                    let sy = rd_fpu(
                                                        c,
                                                        info_ptr.wrapping_add(BI_SCALE + 4),
                                                    );
                                                    let sz = rd_fpu(
                                                        c,
                                                        info_ptr.wrapping_add(BI_SCALE + 8),
                                                    );
                                                    let sw = rd_fpu(
                                                        c,
                                                        info_ptr.wrapping_add(BI_SCALE + 12),
                                                    );
                                                    let nx = FpuF32(data0) * sx;
                                                    let ny = FpuF32(data1) * sy;
                                                    let nz = FpuF32(data2) * sz;
                                                    pos[0] = VuF32(nx.0);
                                                    pos[1] = VuF32(ny.0);
                                                    pos[2] = VuF32(nz.0);
                                                    pos[3] = VuF32(sw.0);
                                                }
                                                let parent = c.lh(info_ptr.wrapping_add(BI_PARENT))
                                                    as i16
                                                    as i32;
                                                if parent == -1 {
                                                    pos = transform_xf(c, layer, pos);
                                                }
                                                if weight.eq_s(FpuF32::ONE) {
                                                    if b < 0 || (b as usize) >= MAX_BONES {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: bone index",
                                                        );
                                                        return Ok(());
                                                    }
                                                    pos_done[b as usize] = true;
                                                    let Some(e) = lp.pos_at(b) else {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: local position past its block",
                                                        );
                                                        return Ok(());
                                                    };
                                                    *e = entry_of(pos);
                                                } else {
                                                    let Some(e) = lp.pos_at(b) else {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: local position past its block",
                                                        );
                                                        return Ok(());
                                                    };
                                                    *e = entry_of(lerp4(
                                                        v4_of(e),
                                                        pos,
                                                        VuF32(weight.0),
                                                    ));
                                                }
                                            }

                                            let flags2 =
                                                c.lhu(info_ptr.wrapping_add(BI_FLAGS)) as u32;
                                            if (flags2 & 2) != 0 {
                                                let dx = rd32(
                                                    c,
                                                    data_buf.wrapping_add(chan.wrapping_shl(2)),
                                                );
                                                let dy = rd32(
                                                    c,
                                                    data_buf.wrapping_add(
                                                        chan.wrapping_add(1).wrapping_shl(2),
                                                    ),
                                                );
                                                let dz = rd32(
                                                    c,
                                                    data_buf.wrapping_add(
                                                        chan.wrapping_add(2).wrapping_shl(2),
                                                    ),
                                                );
                                                let mut rot = quat_from_vector_part([dx, dy, dz]);
                                                let remap_rot =
                                                    rd_i32(c, layer.wrapping_add(L_REMAP));
                                                if remap_rot != 0 {
                                                    let s0 = c
                                                        .lbu(info_ptr.wrapping_add(BI_SWIZZLE))
                                                        as u8;
                                                    let s1 = c
                                                        .lbu(info_ptr.wrapping_add(BI_SWIZZLE + 1))
                                                        as u8;
                                                    let s2 = c
                                                        .lbu(info_ptr.wrapping_add(BI_SWIZZLE + 2))
                                                        as u8;
                                                    let s3 = c
                                                        .lbu(info_ptr.wrapping_add(BI_SWIZZLE + 3))
                                                        as u8;
                                                    let q = rot;
                                                    let qx = swizzle_lane(c, q, s0);
                                                    let qy = swizzle_lane(c, q, s1);
                                                    let qz = swizzle_lane(c, q, s2);
                                                    let qw = swizzle_lane(c, q, s3);
                                                    rot = [qx, qy, qz, qw];
                                                }
                                                let parent = c.lh(info_ptr.wrapping_add(BI_PARENT))
                                                    as i16
                                                    as i32;
                                                if parent == -1 {
                                                    let xf_rot =
                                                        rd_v4(c, layer.wrapping_add(L_XF_ROT));
                                                    rot = quat_mul(xf_rot, rot);
                                                }
                                                if weight.eq_s(FpuF32::ONE) {
                                                    if b < 0 || (b as usize) >= MAX_BONES {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: bone index",
                                                        );
                                                        return Ok(());
                                                    }
                                                    rot_done[b as usize] = true;
                                                    let Some(e) = lp.rot_at(b) else {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: local rotation past its block",
                                                        );
                                                        return Ok(());
                                                    };
                                                    *e = entry_of(rot);
                                                } else {
                                                    let Some(e) = lp.rot_at(b) else {
                                                        (c.hooks.fatal)(
                                                            c,
                                                            ENTRY,
                                                            "RiderModel_BlendAnimPose: local rotation past its block",
                                                        );
                                                        return Ok(());
                                                    };
                                                    *e = entry_of(nlerp4(
                                                        v4_of(e),
                                                        rot,
                                                        VuF32(weight.0),
                                                    ));
                                                }
                                            }
                                        }
                                        b = b.wrapping_add(1);
                                        info_ptr = info_ptr.wrapping_add(BI_SIZE);
                                    }
                                }
                            }
                        }
                        k = k.wrapping_add(1);
                    }
                }
                i = i.wrapping_add(1);
            }
            g_idx += 1;
        }
    }

    // --- Phase 3: rest pose for undriven bones, zero undriven morph targets. --------------------
    let num_parts = h.num_parts;
    if num_parts > 0 {
        let mut g = 0i32;
        loop {
            let Some(pv) = part_view(c, h, g as u32) else {
                (c.hooks.fatal)(c, ENTRY, "RiderModel_BlendAnimPose: part past its block");
                return Ok(());
            };
            if pv.num_bones > 0 {
                let mut j = 0i32;
                let mut info = pv.bone_names.wrapping_add(0x30);
                loop {
                    let b = j.wrapping_add(pv.first_bone);
                    if b < 0 || (b as usize) >= MAX_BONES {
                        (c.hooks.fatal)(c, ENTRY, "RiderModel_BlendAnimPose: bone index");
                        return Ok(());
                    }
                    if !pos_done[b as usize] {
                        let pos = rd_v4(c, info.wrapping_sub(0x10));
                        let Some(e) = lp.pos_at(b) else {
                            (c.hooks.fatal)(
                                c,
                                ENTRY,
                                "RiderModel_BlendAnimPose: local position past its block",
                            );
                            return Ok(());
                        };
                        *e = entry_of(pos);
                    }
                    if !rot_done[b as usize] {
                        let rot = rd_v4(c, info);
                        let Some(e) = lp.rot_at(b) else {
                            (c.hooks.fatal)(
                                c,
                                ENTRY,
                                "RiderModel_BlendAnimPose: local rotation past its block",
                            );
                            return Ok(());
                        };
                        *e = entry_of(rot);
                    }
                    j = j.wrapping_add(1);
                    info = info.wrapping_add(BI_SIZE);
                    if !((j as i64) < (pv.num_bones as i64)) {
                        break;
                    }
                }
            }
            let morph_idx = pv.morph_index;
            if morph_idx >= 0 {
                if (morph_idx as usize) >= MAX_MORPHS {
                    (c.hooks.fatal)(c, ENTRY, "RiderModel_BlendAnimPose: morph index");
                    return Ok(());
                }
                if !chan_done[morph_idx as usize] {
                    let off = pv.morph_offset;
                    let cnt = pv.num_morph_targs;
                    if cnt > 0 {
                        let dst = h.morph_values.wrapping_add((off as u32).wrapping_shl(2));
                        let mut j = 0u32;
                        while j < cnt as u32 {
                            wr32(c, dst.wrapping_add(j.wrapping_shl(2)), 0);
                            j = j.wrapping_add(1);
                        }
                    }
                }
            }
            let next = g.wrapping_add(1);
            if !((next as i64) < (num_parts as i64)) {
                break;
            }
            g = next;
        }
    }
    Ok(())
}

/// The register adapter: `RiderModel_BlendAnimPose(model = a0, nLayers = a1, layers = a2,
/// useMask2 = a3)`.
fn a_rider_model_blend_anim_pose(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_model_blend_anim_pose(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0030_f2b0,
    a_rider_model_blend_anim_pose,
    "RiderModel_BlendAnimPose",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// `AdfDataSource` offsets of the clips and the entries (fixtures write them raw).
    const BANK_CLIPS: u32 = 0x08;
    const BANK_ENTRIES: u32 = 0x0c;
    /// The model (`cAnimModel`).
    const AM_NUM_PARTS: u32 = 0x08;
    const AM_PARTS: u32 = 0x0c;
    const AM_NUM_BONES: u32 = 0x10;
    const AM_MAX_PART_INDEX: u32 = 0x14;
    const AM_PART_INDEX: u32 = 0x1c;
    /// `boneChannelIndex` (`+0x20`), the two local pose arrays (`+0x24`/`+0x28`), the morph values
    /// pointer (`+0x3c`), and the two 64-bit part masks (`+0x150`/`+0x158`).
    const AM_BONE_CHANNEL: u32 = 0x20;
    const AM_LOCAL_POS: u32 = 0x24;
    const AM_LOCAL_ROT: u32 = 0x28;
    const AM_MORPH_VALUES: u32 = 0x3c;
    const AM_MASK: u32 = 0x150;
    const AM_MIN_MASK: u32 = 0x158;

    /// A model part (`sAnimModelPart`, 0x58 bytes).
    const P_SIZE: u32 = 0x58;
    const P_FIRST_BONE: u32 = 0x04;
    const P_MORPH_OFFSET: u32 = 0x08;
    const P_MORPH_INDEX: u32 = 0x0c;
    const P_MASK: u32 = 0x10;
    const P_BONE_NAMES: u32 = 0x38;
    const P_MORPH_TARG_INFO: u32 = 0x40;
    const P_NUM_BONES: u32 = 0x44;
    const P_NUM_MORPH_TARGS: u32 = 0x4c;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `animmodel`).
    const GATE: u32 = DATA + 0x4a70;
    const MAGIC: u32 = 0x5e32_0038;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FX: u32 = DATA + 0x174_0000;
    const MODEL: u32 = FX + 0x0000;
    const PARTS: u32 = FX + 0x0200;
    const PART_INDEX: u32 = FX + 0x0400;
    const BONE_CHANNEL: u32 = FX + 0x0440;
    const LOCAL_POS: u32 = FX + 0x0500;
    const LOCAL_ROT: u32 = FX + 0x0600;
    const MORPH_VALUES: u32 = FX + 0x0700;
    const BONE_INFOS: u32 = FX + 0x0900;
    const MORPH_TARG: u32 = FX + 0x1300;
    const LAYERS: u32 = FX + 0x0d00;
    const BANKS: u32 = FX + 0x0f00;
    const BANK0: u32 = FX + 0x0f10;
    const BANK1: u32 = FX + 0x0f20;
    const CLIPS0: u32 = FX + 0x1000;
    const CLIPS1: u32 = FX + 0x1080;
    const ENTRIES0: u32 = FX + 0x1100;
    const ENTRIES1: u32 = FX + 0x1180;
    const COUNTER: u32 = FX + 0x1200;

    const SAMPLE_VALUES: [u32; 16] = [
        0xbf60_0000,
        0xbf20_0000,
        0xbea0_0000,
        0xbe00_0000,
        0x0000_0000,
        0x3e80_0000,
        0x3f80_0000,
        0x3fc0_0000,
        0x4000_0000,
        0x4040_0000,
        0x4090_0000,
        0xbf80_0000,
        0xc040_0000,
        0xc0a0_0000,
        0x3f00_0000,
        0x4049_0fdb,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_v4(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for (i, w) in v.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    fn put_v4_r(c: &mut Cpu, r: &mut Rng, a: u32) {
        let x = rb(r);
        let y = rb(r);
        let z = rb(r);
        let w = rb(r);
        put_v4(c, a, [x, y, z, w]);
    }

    fn rb(r: &mut Rng) -> u32 {
        const T: [u32; 14] = [
            0x0000_0000,
            0x8000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x3f00_0000,
            0x4000_0000,
            0xc020_0000,
            0x4040_0000,
            0x3e80_0000,
            0xbf40_0000,
            0x4120_0000,
            0xc120_0000,
            0x0000_0001,
            0x3e80_0000,
        ];
        if r.next_u32() % 5 == 0 {
            r.f32(4.0)
        } else {
            T[(r.next_u32() as usize) % T.len()]
        }
    }

    fn set_clip(c: &mut Cpu, at: u32, first: u32, n: u32, stride: u32) {
        put32(c, at, 0);
        put32(c, at + CLIP_FIRST_ENTRY, first);
        c.bus.write16(at + CLIP_NUM_CHANNELS, n as u16);
        c.bus.write16(at + CLIP_STRIDE, stride as u16);
        put32(c, at + 0x0c, 0);
        put32(c, at + 0x10, 0);
    }

    fn set_entries(c: &mut Cpu, base: u32, parts: &[u8]) {
        for (i, part) in parts.iter().enumerate() {
            let at = base + 8 * i as u32;
            put32(c, at, 0);
            c.bus.write8(at + ENTRY_PART, *part);
            c.bus.write16(at + 6, 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `AnimDataBase_SampleChannel` fake: writes `min(max, 0x80)` deterministic finite floats
    /// at `out`. Call index counts the calls; the answer depends only on the call index,
    /// channel and lane.
    fn fake_sample(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sample),
                ssx3_ee::s10::f_00311318__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        let layer = c.g[A2][0] as u32;
        let channel = c.g[A3][0] as u32;
        let max = c.g[T1][0] as u32;
        let call = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, call.wrapping_add(1));
        let n = max.min(0x80);
        let mut j = 0u32;
        while j < n {
            let h = fakes::mix(
                ((call as u64) << 40)
                    ^ ((channel as u64) << 24)
                    ^ ((layer as u64) << 8)
                    ^ j as u64
                    ^ 0x9e37_0000,
            );
            c.bus.write32(
                out + 4 * j,
                SAMPLE_VALUES[(h as usize) % SAMPLE_VALUES.len()],
            );
            j += 1;
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311318),
                fake_sample,
                prev_cell(fake_sample),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn sample_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            MEM_FILL | MEM_COPY => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s10::f_0030f2b0__generated(c);
    }

    fn typed(c: &mut Cpu) {
        a_rider_model_blend_anim_pose(c);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        c.pc = ENTRY;
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.bus.write32(GATE, MAGIC);
        arm(c);
        // Same initial stack bytes on both sides; old/typed use the old frame addresses.
        let mut a = SP.wrapping_sub(0x6000);
        while a < SP {
            c.bus.write32(a, r.next_u32());
            a += 4;
        }
        // .sdata weight constants and t4vect_Origin fixture reads.
        c.bus.write32(GAME_GP.wrapping_sub(0x323c), 0x3cf5_c28f);
        c.bus.write32(GAME_GP.wrapping_sub(0x3238), 0x3f78_51ec);
        put_v4_r(c, &mut r, ORIGIN);

        put32(c, GAME_GP + 0x0d08, BANKS);
        put32(c, BANKS, BANK0);
        put32(c, BANKS + 4, BANK1);
        put32(c, BANK0 + BANK_CLIPS, CLIPS0);
        put32(c, BANK0 + BANK_ENTRIES, ENTRIES0);
        put32(c, BANK1 + BANK_CLIPS, CLIPS1);
        put32(c, BANK1 + BANK_ENTRIES, ENTRIES1);
        set_clip(c, CLIPS0, 0, 0, 1);
        set_clip(c, CLIPS0 + CLIP_SIZE, 0, 4, 1);
        set_clip(c, CLIPS0 + 2 * CLIP_SIZE, 0, 2, 1);
        set_clip(c, CLIPS0 + 3 * CLIP_SIZE, 2, 3, 2);
        set_clip(c, CLIPS1, 0, 3, 1);
        set_clip(c, CLIPS1 + CLIP_SIZE, 1, 2, 2);
        set_clip(c, CLIPS1 + 2 * CLIP_SIZE, 0, 1, 1);
        set_clip(c, CLIPS1 + 3 * CLIP_SIZE, 3, 1, 1);
        set_entries(c, ENTRIES0, &[0, 1, 3, 2, 4, 0, 1, 3]);
        set_entries(c, ENTRIES1, &[1, 3, 0, 2, 4, 1, 3, 0]);

        // Model.
        for i in 0..0x200u32 / 4 {
            put32(c, MODEL + 4 * i, r.next_u32());
        }
        put32(c, MODEL + AM_NUM_PARTS, if seed % 8 == 0 { 0 } else { 4 });
        put32(c, MODEL + AM_PARTS, PARTS);
        put32(c, MODEL + AM_NUM_BONES, 4);
        put32(c, MODEL + AM_MAX_PART_INDEX, 3);
        put32(c, MODEL + AM_PART_INDEX, PART_INDEX);
        c.note_block(PART_INDEX, 8 * 4);
        c.note_block(PARTS, 4 * P_SIZE);
        put32(c, MODEL + AM_BONE_CHANNEL, BONE_CHANNEL);
        c.note_block(BONE_CHANNEL, 16 * 4);
        put32(c, MODEL + AM_LOCAL_POS, LOCAL_POS);
        c.note_block(LOCAL_POS, 16 * 16);
        put32(c, MODEL + AM_LOCAL_ROT, LOCAL_ROT);
        c.note_block(LOCAL_ROT, 16 * 16);
        put32(c, MODEL + AM_MORPH_VALUES, MORPH_VALUES);
        put64(c, MODEL + AM_MASK, 0x7f);
        let min_mask: u64 = if (seed / 4) % 2 == 0 { 0x7f } else { 0x35 };
        put64(c, MODEL + AM_MIN_MASK, min_mask);

        // Index tables and pose / morph arrays.
        for i in 0..8u32 {
            let v = match i {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 3,
                4 => 0,
                _ => 0xffff_ffff,
            };
            put32(c, PART_INDEX + 4 * i, v);
            put32(c, BONE_CHANNEL + 4 * i, i);
        }
        for i in 8..16u32 {
            put32(c, BONE_CHANNEL + 4 * i, i);
        }
        for i in 0..16u32 {
            put_v4_r(c, &mut r, LOCAL_POS + 16 * i);
            put_v4_r(c, &mut r, LOCAL_ROT + 16 * i);
        }
        for i in 0..64u32 {
            put32(c, MORPH_VALUES + 4 * i, rb(&mut r));
        }
        for part in 0..4u32 {
            for j in 0..4u32 {
                put32(c, MORPH_TARG + 0x10 * part + 4 * j, j % 3);
            }
        }

        // Parts (4 slots of 0x58 bytes).
        for slot in 0..4u32 {
            let p = PARTS + P_SIZE * slot;
            for i in 0..P_SIZE / 4 {
                put32(c, p + 4 * i, 0);
            }
            let (first, morph_off, morph_idx, mask, num_bones, num_morph): (
                u32,
                u32,
                i32,
                u64,
                u32,
                u32,
            ) = match slot {
                0 => (0, 0, 0, (1u64 << 0) | (1 << 1) | (1 << 4) | 0x100, 2, 2),
                1 => (3, 2, 1, (1u64 << 5) | 0x100, 0, 2),
                2 => (3, 4, -1, 1u64 << 3, 1, 0),
                _ => (
                    2,
                    6,
                    2,
                    (1u64 << 2) | (1 << 6) | 0x100,
                    1,
                    if seed % 3 == 0 { 0 } else { 1 },
                ),
            };
            put32(c, p + P_FIRST_BONE, first);
            put32(c, p + P_MORPH_OFFSET, morph_off);
            put32(c, p + P_MORPH_INDEX, morph_idx as u32);
            put64(c, p + P_MASK, mask);
            put32(c, p + P_BONE_NAMES, BONE_INFOS + 0x100 * slot);
            put32(c, p + P_MORPH_TARG_INFO, MORPH_TARG + 0x10 * slot);
            put32(c, p + P_NUM_BONES, num_bones);
            put32(c, p + P_NUM_MORPH_TARGS, num_morph);
        }

        // Bone infos: slot0 has two bones, slot2 one, slot3 one; slot1 none.
        for slot in 0..4u32 {
            let base = BONE_INFOS + 0x100 * slot;
            for i in 0..0x100u32 / 4 {
                put32(c, base + 4 * i, r.next_u32());
            }
            let n: u32 = if slot == 0 {
                2
            } else if slot == 1 {
                0
            } else {
                1
            };
            for bone in 0..n {
                let info = base + BI_SIZE * bone;
                let idx = slot as i32 * 2 + bone as i32;
                let parent: i32 = if (seed as i32 + idx) % 3 == 0 { -1 } else { 0 };
                c.bus.write16(info + BI_PARENT, parent as u16);
                let flags = match (seed / 2 + slot + bone) % 4 {
                    0 => 3u16,
                    1 => 1,
                    2 => 2,
                    _ => 0,
                };
                c.bus.write16(info + BI_FLAGS, flags);
                c.bus
                    .write16(info + BI_ALT_SLOT, ((seed / 3 + slot + bone) % 3) as u16);
                let sw = match ((seed / 2 + slot + bone) % 3) as u32 {
                    0 => [0u8, 1, 2, 3],
                    1 => [4, 5, 6, 7],
                    _ => [3, 4, 0, 7],
                };
                for (j, b) in sw.iter().enumerate() {
                    c.bus.write8(info + BI_SWIZZLE + j as u32, *b);
                }
                put_v4_r(c, &mut r, info + BI_POS);
                put_v4_r(c, &mut r, info + BI_ROT);
                let sw_scale: u32 = if (seed + idx as u32) % 4 == 0 {
                    0
                } else {
                    0x3f80_0000
                };
                let s0 = rb(&mut r);
                let s1 = rb(&mut r);
                let s2 = rb(&mut r);
                put_v4(c, info + BI_SCALE, [s0, s1, s2, sw_scale]);
            }
        }

        // Layers.
        for l in 0..4u32 {
            let base = LAYERS + L_SIZE * l;
            for i in 0..L_SIZE / 4 {
                put32(c, base + 4 * i, r.next_u32());
            }
            let id = match l {
                0 => 0x100u32,
                1 => 0x001,
                2 => match (seed / 8) % 3 {
                    0 => 0,
                    1 => 0x300,
                    _ => 0x200,
                },
                _ => match (seed / 16) % 2 {
                    0 => 0x001,
                    _ => 0x101,
                },
            };
            let weight: f32 = match l {
                0 => {
                    if (seed / 2) % 3 == 0 {
                        1.5
                    } else {
                        1.0
                    }
                }
                1 => [0.5f32, 0.8, 1.0][((seed / 3) % 3) as usize],
                2 => [0.04f32, 0.5, 0.08][((seed / 5) % 3) as usize],
                _ => {
                    if seed % 2 == 0 {
                        0.01
                    } else {
                        0.0
                    }
                }
            };
            let priority: i32 = match l {
                0 => 5,
                1 => {
                    if (seed / 4) % 2 == 0 {
                        4
                    } else {
                        5
                    }
                }
                2 => {
                    if (seed / 6) % 2 == 0 {
                        3
                    } else {
                        5
                    }
                }
                _ => {
                    if (seed / 7) % 2 == 0 {
                        2
                    } else {
                        5
                    }
                }
            };
            let mask: u64 = match l {
                0 => 0x1ff,
                1 => match seed % 4 {
                    0 => 0x37,
                    1 => 0x15,
                    2 => 0x6f,
                    _ => 0x7f,
                },
                2 => match (seed / 2) % 4 {
                    0 => 0x15,
                    1 => 0x02,
                    2 => 0x55,
                    _ => 0x00,
                },
                _ => match (seed / 3) % 3 {
                    0 => 0x00,
                    1 => 0x15,
                    _ => 0x7f,
                },
            };
            let remap = match l {
                0 => ((seed / 7) % 2) as u32,
                1 => ((seed / 3) % 2) as u32,
                2 => ((seed / 5) % 2) as u32,
                _ => ((seed / 11) % 2) as u32,
            };
            put32(c, base + L_ID, id);
            put32(c, base + L_PRIORITY, priority as u32);
            put32(c, base + L_WEIGHT, weight.to_bits());
            put64(c, base + L_MASK, mask);
            put32(c, base + L_REMAP, remap);
            put_v4_r(c, &mut r, base + L_XF_POS);
            put_v4_r(c, &mut r, base + L_XF_ROT);
        }

        put32(c, COUNTER, 0);
        let n_layers = match seed % 5 {
            0 => 0u32,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 4,
        };
        let use_mask2 = ((seed / 2) & 1) as u32;
        c.g[A0][0] = sx(MODEL);
        c.g[A1][0] = sx(n_layers);
        c.g[A2][0] = sx(LAYERS);
        c.g[A3][0] = sx(use_mask2);
    }

    /// Branches reached: `nLayers <= 0`; weight below 0.03 (zeroing group weights), weight
    /// zero and one in phase 2, non-one lerp weights, priority pass reset with `acc > 1`
    /// clamp and without, group `in == 0`, `out == 0` and split (with `i == 0` skip and `i > 0`
    /// copy), mask intersection with model/layer/min masks (`useMask2` 0 and 1); channel
    /// counts 0 (phase-1 mask skip, zeroing the layer's weights) and >0, part beyond
    /// `maxPartIndex`, negative `partIndex`, part mask vs group mask, all four part slots;
    /// morph `NumMorphTargs` 0 and >0, morph channel bit on/off, weight 1 / non-1 morph dst
    /// and lerp, `unk_40` direct and remapped sampling; bones `numBones` 0 and >0, mask bit
    /// skip, `unk_40` channel selection, flags pos-only/rot-only/both/neither,
    /// `posDone`/`rotDone` set and clear, parent -1 vs 0, direction (`w == 0`) and point
    /// transform, swizzle components `< 4` and `>= 4`, quaternion product, `nlerp` and
    /// position lerp; phase 3 `numParts` 0 and >0, `numBones` 0 and >0, rest pose fills,
    /// morph target zeroing and `chanDone` skip, negative `PartMorphIndex` skip. Not reached:
    /// `nGroups <= 0` (groups starts at one and never shrinks), the phase-2 empty-clip branch
    /// (a zero-channel clip clears the layer's mask, so phase 1 zeroes its weights), and
    /// out-of-range swizzle/bone/morph indices or negative counts (fatal/invalid inputs).
    #[test]
    fn rider_model_blend_anim_pose_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            120,
            &setup,
            sample_map,
            &[SP.wrapping_sub(0x6000)..SP],
        );
    }
}

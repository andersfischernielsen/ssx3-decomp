//! `src/animation/animmodel.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-animmodel-1`): the animated model's part visibility, its renderers, the
//! replay state transfer, the animation data base and the ADF data source.
//!
//! The model (`cAnimModel`, called `RiderModel` in the old names), its parts, the part index and
//! the LOD refs are typed (`ssx3_game_base::anim_model`), and so are the data base
//! (`cAnimDataBase`), the data sources (`cAdfDataSource`) and the channel cache nodes
//! (`ssx3_game_base::anim`; a node's decoder state at `+4` stays guest). A part,
//! LOD slot or reference the typed arrays do not hold halts with a message where the old bodies
//! read whatever was in memory.
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`].
//!
//! Calls into code that is still register-level stay `gcall`s by address (the renderer's vtable
//! slots, the stream's `write`, `memset`, the cache allocator / decoder / curve evaluator, the
//! functions of this unit that call each other), so the call logs match the old bodies'.
//! Buffers a register-level callee fills (the sampled position and rotation of
//! `RiderModel_SamplePartTransform`) are lent guest memory (`scratch::lend`, zeroed first), one
//! lend per call, read into Rust right after it.
//!
//! Floats: everything that reaches RAM goes through `FpuF32` (the FPU code) or `VuF32` (the VU0
//! macro code), in the operation order of the old bodies; the integer MMI trick that completes a
//! sampled quaternion (`quat_lane`) is written lane by lane on the words.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, the
//! scratch values the old bodies left in registers (including the VU0 registers and the FPU
//! condition bit), and the stale stack words a sampled curve buffer would keep when the chunk
//! has fewer curves than asked for (the buffers are zeroed instead).

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, combine_rows};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    AdfDataSource, AnimDataBase, ChanCacheNode, read_chan_node, read_database, read_source,
    with_chan_node, with_source,
};
use ssx3_game_base::anim_model::{
    LodRef, ModelPart, part_slot, read_model, read_record, with_model, with_record,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `memset(dst, value, size)`.
const MEMSET: u32 = 0x0041_6210;
/// `cAnimDataBase::initChanCache` (`AnimDataBase_ResetChanCacheTable`).
const RESET_CHAN_CACHE: u32 = 0x0031_10d0;
/// `cAnimDataBase::purgeChanCache` (`AnimDataBase_FreeChanCaches`).
const FREE_CHAN_CACHES: u32 = 0x0031_1110;
/// `operator delete(void*)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemFree(ptr)`.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `AnimDataBase_AllocChanCache(bank, curves)`.
const ALLOC_CHAN_CACHE: u32 = 0x0031_0f18;
/// `AnimDataBase_DecodeChanCache(accessor, data, frames, channels)`.
const DECODE_CHAN_CACHE: u32 = 0x0031_30a8;
/// `AnimDataBase_EvalChanCurves(accessor, first, limit, out, frame)`.
const EVAL_CHAN_CURVES: u32 = 0x0031_2c20;
/// `AnimDataBase_SampleChannel(db, out, anim, channel, first, max)`.
const SAMPLE_CHANNEL: u32 = 0x0031_1318;

// --- Guest data. -------------------------------------------------------------------------------

/// The per-bone channel offsets (`boneChannelIndex`, allocation tag `BoneChannelOffset`): one
/// word per bone, the index of the bone's first curve in the clip's channel data. The view is
/// the whole allocation (from the pointer to the end of its block): `words` and, when the block
/// is not a whole number of words, the `tail` bytes, so the round trip is exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoneChannelIndex {
    words: Vec<u32>,
    tail: Vec<u8>,
}

impl BoneChannelIndex {
    /// The offset of bone `i`; `None` past the block.
    pub fn get(&self, i: u32) -> Option<u32> {
        self.words.get(i as usize).copied()
    }

    /// Set the offset of bone `i`; `false` past the block.
    pub fn set(&mut self, i: u32, v: u32) -> bool {
        match self.words.get_mut(i as usize) {
            Some(w) => {
                *w = v;
                true
            }
            None => false,
        }
    }

    /// The number of whole words in the block.
    pub fn len(&self) -> u32 {
        self.words.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl ssx3_ee_rt::GuestArray for BoneChannelIndex {
    fn load(bus: &mut ssx3_ee_rt::Bus, addr: u32, len: u32) -> Self {
        let n = len / 4;
        BoneChannelIndex {
            words: (0..n)
                .map(|i| bus.read32(addr.wrapping_add(4 * i)))
                .collect(),
            tail: (n * 4..len)
                .map(|i| bus.read8(addr.wrapping_add(i)))
                .collect(),
        }
    }

    fn store(&self, bus: &mut ssx3_ee_rt::Bus, addr: u32) {
        for (i, &w) in self.words.iter().enumerate() {
            bus.write32(addr.wrapping_add(4 * i as u32), w);
        }
        let base = 4 * self.words.len() as u32;
        for (i, &b) in self.tail.iter().enumerate() {
            bus.write8(addr.wrapping_add(base + i as u32), b);
        }
    }
}

/// An array of fixed-size records of `N` raw words (one per bone), the whole allocation: whole
/// records and, when the block is not a whole number of records, the `tail` bytes, so every bit
/// pattern round-trips. The typed views of the model's per-bone arrays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordRecords<const N: usize> {
    entries: Vec<[u32; N]>,
    tail: Vec<u8>,
}

impl<const N: usize> WordRecords<N> {
    /// The record of bone `i`; `None` past the block.
    pub fn get(&self, i: u32) -> Option<&[u32; N]> {
        self.entries.get(i as usize)
    }

    /// The record of bone `i` for writing; `None` past the block.
    pub fn get_mut(&mut self, i: u32) -> Option<&mut [u32; N]> {
        self.entries.get_mut(i as usize)
    }

    /// Set the record of bone `i`; `false` past the block.
    pub fn set(&mut self, i: u32, v: [u32; N]) -> bool {
        match self.entries.get_mut(i as usize) {
            Some(e) => {
                *e = v;
                true
            }
            None => false,
        }
    }

    /// The number of whole records in the block.
    pub fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every record.
    pub fn entries(&self) -> &[[u32; N]] {
        &self.entries
    }

    /// Every record, for writing.
    pub fn entries_mut(&mut self) -> &mut [[u32; N]] {
        &mut self.entries
    }
}

impl<const N: usize> ssx3_ee_rt::GuestArray for WordRecords<N> {
    fn load(bus: &mut ssx3_ee_rt::Bus, addr: u32, len: u32) -> Self {
        let size = 4 * N as u32;
        let n = len / size;
        WordRecords {
            entries: (0..n)
                .map(|i| {
                    let a = addr.wrapping_add(size * i);
                    std::array::from_fn(|j| bus.read32(a.wrapping_add(4 * j as u32)))
                })
                .collect(),
            tail: (n * size..len)
                .map(|i| bus.read8(addr.wrapping_add(i)))
                .collect(),
        }
    }

    fn store(&self, bus: &mut ssx3_ee_rt::Bus, addr: u32) {
        let size = 4 * N as u32;
        for (i, e) in self.entries.iter().enumerate() {
            let a = addr.wrapping_add(size * i as u32);
            for (j, &w) in e.iter().enumerate() {
                bus.write32(a.wrapping_add(4 * j as u32), w);
            }
        }
        let base = size * self.entries.len() as u32;
        for (i, &b) in self.tail.iter().enumerate() {
            bus.write8(addr.wrapping_add(base + i as u32), b);
        }
    }
}

/// One entry of a [`BonePose`]: a `t4Vector` or a quaternion, four raw float words.
pub type PoseEntry = [u32; 4];

/// The model's local pose (`localPos` at `cAnimModel+0x24`, allocation tag `BoneOffset`, and
/// `localRot` at `+0x28`, tag `BoneQuaternion`): one 16-byte entry per bone. Both arrays use this
/// type; they live in different blocks.
pub type BonePose = WordRecords<4>;

/// One bone of the skeleton (`sAnimModelBone`, 32 bytes): the position (`t4Vector`, words 0..4)
/// then the rotation quaternion (words 4..8, `+0x10`), raw float words.
pub type BoneRecord = [u32; 8];

/// The model's skeleton (`bones` at `cAnimModel+0x2c`, allocation tag `SkelPoses`): one
/// [`BoneRecord`] per bone. Written by the pose (`RiderModel_ApplyPose`, the rider's skeleton
/// update and leg IK, `RiderModel_Translate`), read by the bone matrices, the rider's collision,
/// rail and light queries, and streamed by the replay frame (`RiderModel_SaveState`/`LoadState`).
pub type SkelPoses = WordRecords<8>;

/// One bone matrix (`t4Matrix`, 64 bytes): four rows of four raw float words, row 3 the position.
pub type BoneMatrix = [u32; 16];

/// The model's bone matrices (`SkelMatrices` at `cAnimModel+0x30` and `SkelMatricesScaled` at
/// `+0x34`, both allocation tag `SkelMatrices`, separate blocks): one [`BoneMatrix`] per bone.
/// Written by `RiderModel_BuildBoneMatrix` and `RiderModel_Translate`, read by the two render
/// passes, the shadow and the board effects.
pub type SkelMatrices = WordRecords<16>;

/// Record `i` of the [`WordRecords`] array at `array`: the typed array's record when one lives
/// there, else that record's words read from the block (one record, not a load of the whole
/// block per read). `None` when `array` is in no live block or `i` is past its whole records.
pub fn record<const N: usize>(c: &mut Cpu, array: u32, i: u32) -> Option<[u32; N]> {
    if let Some(t) = c.live_array::<WordRecords<N>>(array) {
        return t.get(i).copied();
    }
    let size = 4 * N as u32;
    if i >= c.block_len(array)? / size {
        return None;
    }
    let at = array.wrapping_add(size * i);
    Some(std::array::from_fn(|j| {
        c.bus.read32(at.wrapping_add(4 * j as u32))
    }))
}

/// Write record `i` of the typed [`WordRecords`] array at `array` into its guest bytes and keep
/// the array typed: for a callee that reads only that record through a pointer. Nothing to do
/// when no typed array lives there (the bytes are current).
pub fn expose_record<const N: usize>(c: &mut Cpu, array: u32, i: u32) {
    let Some(rec) = c
        .live_array::<WordRecords<N>>(array)
        .and_then(|t| t.get(i).copied())
    else {
        return;
    };
    let at = array.wrapping_add(4 * N as u32 * i);
    for (j, w) in rec.into_iter().enumerate() {
        c.bus.write32(at.wrapping_add(4 * j as u32), w);
    }
}

/// Write bone `bone`'s record of the model's typed skeleton into its guest bytes, for a callee
/// that reads the bone through a pointer; the skeleton stays typed.
pub fn expose_skel_bone(c: &mut Cpu, model: u32, bone: u32) {
    let array = model_array(c, model, MODEL_BONES);
    expose_record::<8>(c, array, bone);
}

/// `cAnimModel::bones`, `SkelMatrices`, `SkelMatricesScaled`: the model's pointers to its skeleton
/// and its two bone matrix arrays.
pub const MODEL_BONES: u32 = 0x2c;
pub const MODEL_SKEL: u32 = 0x30;
pub const MODEL_SKEL_SCALED: u32 = 0x34;

/// The model's pointer at `field` (`MODEL_BONES`, `MODEL_SKEL`, `MODEL_SKEL_SCALED`,
/// `MODEL_LOCAL_POS` or `MODEL_LOCAL_ROT`), read from the typed model when one lives there.
pub fn model_array(c: &mut Cpu, model: u32, field: u32) -> u32 {
    read_model(c, model, |m| match field {
        MODEL_BONES => m.bones,
        MODEL_SKEL => m.skel_matrices,
        MODEL_SKEL_SCALED => m.skel_matrices_scaled,
        MODEL_LOCAL_POS => m.local_pos,
        MODEL_LOCAL_ROT => m.local_rot,
        _ => panic!("cAnimModel+{field:#x} is not a per-bone array"),
    })
}

/// Bone `bone`'s record of the model's skeleton; `None` when the pointer is in no live block or
/// the bone is past it (the caller halts). Reads the typed array when there is one, else the
/// block as it is.
pub fn skel_bone(c: &mut Cpu, model: u32, bone: u32) -> Option<BoneRecord> {
    let array = model_array(c, model, MODEL_BONES);
    record(c, array, bone)
}

/// Set bone `bone`'s record of the model's skeleton; `false` when the pointer is in no live block
/// or the bone is past it (the caller halts).
pub fn set_skel_bone(c: &mut Cpu, model: u32, bone: u32, rec: BoneRecord) -> bool {
    let array = model_array(c, model, MODEL_BONES);
    c.array::<SkelPoses>(array)
        .map(|t| t.set(bone, rec))
        .unwrap_or(false)
}

/// Bone `bone`'s matrix of the array the model keeps at `field` (`MODEL_SKEL` or
/// `MODEL_SKEL_SCALED`); `None` when the pointer is in no live block or the bone is past it (the
/// caller halts). Reads the typed array when there is one, else the block as it is.
pub fn skel_matrix(c: &mut Cpu, model: u32, field: u32, bone: u32) -> Option<BoneMatrix> {
    let array = model_array(c, model, field);
    record(c, array, bone)
}

/// Set bone `bone`'s matrix of the array at `field`; `false` when the pointer is in no live block
/// or the bone is past it (the caller halts).
pub fn set_skel_matrix(c: &mut Cpu, model: u32, field: u32, bone: u32, m: BoneMatrix) -> bool {
    let array = model_array(c, model, field);
    c.array::<SkelMatrices>(array)
        .map(|t| t.set(bone, m))
        .unwrap_or(false)
}

/// `cAnimModel::localPos` / `localRot`: the model's pointers to its two local pose arrays.
pub const MODEL_LOCAL_POS: u32 = 0x24;
pub const MODEL_LOCAL_ROT: u32 = 0x28;

/// Bone `bone`'s entry of the pose array the model keeps at `field` (`MODEL_LOCAL_POS` or
/// `MODEL_LOCAL_ROT`); `None` when the pointer is in no live block or the bone is past it (the
/// caller halts). Reads the typed array when there is one, else the block as it is.
pub fn local_pose_entry(c: &mut Cpu, model: u32, field: u32, bone: u32) -> Option<PoseEntry> {
    let array = model_array(c, model, field);
    record(c, array, bone)
}

/// Set bone `bone`'s entry of the pose array at `field`; `false` when the pointer is in no live
/// block or the bone is past it (the caller halts).
pub fn set_local_pose_entry(
    c: &mut Cpu,
    model: u32,
    field: u32,
    bone: u32,
    entry: PoseEntry,
) -> bool {
    let array = model_array(c, model, field);
    c.array::<BonePose>(array)
        .map(|t| t.set(bone, entry))
        .unwrap_or(false)
}

// A bone name record (`boneNames[i]`, 0x50 bytes) as the sampler reads it.
const BN_PARENT: u32 = 0x10;
const BN_ALT_SLOT: u32 = 0x16;
/// The four axis selectors of the rotation remap (used in the order +0x1b, +0x18, +0x19, +0x1a).
const BN_AXIS: u32 = 0x18;
const BN_SCALE: u32 = 0x40;

// The render context (`gp + 0x2a90`): its vtable pointer.
const CTX_PTR: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
/// The vtable slots the renderers call (`{ i16 delta; i16; u32 fn }` at the offset): the blend
/// matrix generator, the model draw and the shadow draw.
const VT_MATRICES: u32 = 0x378;
const VT_DRAW: u32 = 0x318;
const VT_DRAW_SHADOW: u32 = 0x320;
/// The model-pass and shadow-pass matrix arrays (`D_004FC420`, `D_004FD420`).
const MATS_RENDER: u32 = 0x004f_c420;
const MATS_SHADOW: u32 = 0x004f_d420;

// The animation data base (`cAnimDataBase`): `gp + 0xd08` holds the table of loaded banks.
const ANIM_DBS_GP: u32 = 0xd08;
const DB_SIZE: u32 = 0x3fc;

// An animation header (`tAdfAnimHeader`, 0x14 bytes).
const AH_SIZE: u32 = 0x14;
const AH_CHUNK_INDEX: u32 = 0x4;
const AH_NUM_PARTS: u32 = 0x8;
const AH_CHUNKS_PER_PART: u32 = 0xa;
const AH_NUM_FRAMES: u32 = 0xc;
const AH_FRAMES_PER_CHUNK: u32 = 0xe;

// A chunk (`tAdfAnimChunk`, 8 bytes).
const AC_PART_ID: u32 = 0x4;
const AC_CACHE_SLOT: u32 = 0x5;
const AC_NUM_FRAMES: u32 = 0x6;

// The channel caches: per part id a pool of nodes (`gChanCache`) and the next node to reuse
// (`gChanCacheLRU`), 48 words each; a node (`tCmpChanCache`, 0x24 bytes).
const CHAN_CACHE: u32 = 0x004f_e7a0;
const CHAN_CACHE_LRU: u32 = 0x004f_e860;
const CHAN_CACHE_WORDS: u32 = 48;
const CN_SIZE: u32 = 0x24;
const CN_ACCESS: u32 = 0x4;

// The animation state (the anim ref): word 0 is `bank | clip << 8`, the time follows.
const ST_TIME: u32 = 0x4;
const ST_ROOT_POS: u32 = 0x20;
const ST_ROOT_ROT: u32 = 0x30;
/// Use the alternate curves, scale the position and remap the rotation axes.
const ST_ALT: u32 = 0x40;

/// The identity transform (position, rotation) at `0x500000 - 0xdd0`, and the origin a root
/// position is taken relative to (`0x500000 - 0xed0`).
const IDENTITY_XF: u32 = 0x004f_f230;
const ROOT_ORIGIN: u32 = 0x004f_f130;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The bank `bank` of the data base at `dbs` (`DataSources[bank]`; a bank byte past the array
/// reads the word after the object, as the old code did).
fn data_source(c: &mut Cpu, dbs: u32, bank: u32) -> u32 {
    if bank < 255 {
        read_database(c, dbs, |d| d.data_sources[bank as usize])
    } else {
        rd32(c, dbs.wrapping_add(bank << 2))
    }
}

/// `gp + off`.
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Four VU lanes (x, y, z, w) from a quadword.
type Lanes = [VuF32; 4];

fn rd_lanes(c: &mut Cpu, a: u32) -> Lanes {
    [
        VuF32(rd32(c, a)),
        VuF32(rd32(c, a.wrapping_add(4))),
        VuF32(rd32(c, a.wrapping_add(8))),
        VuF32(rd32(c, a.wrapping_add(12))),
    ]
}

fn wr_lanes(c: &mut Cpu, a: u32, v: Lanes) {
    for (i, l) in v.iter().enumerate() {
        wr32(c, a.wrapping_add(4 * i as u32), l.0);
    }
}

/// A call with up to eight register arguments (a0-a3, then t0-t3); the unlisted ones of a0-a3
/// are zeroed by `gcall`.
fn call(c: &mut Cpu, f: u32, a: &[u32]) -> R<u32> {
    for (i, v) in a.iter().enumerate().skip(4).take(4) {
        c.g[T0 + i - 4][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// The adapter epilogue of a function that made calls: its result and the caller's return
/// address back (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<Option<u32>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Part visibility. --------------------------------------------------------------------------

/// A part array or LOD slot the old body would have read as garbage: halt.
fn halt_part(c: &mut Cpu, entry: u32) {
    (c.hooks.fatal)(
        c,
        entry,
        "cAnimModel: part array missing, part past its block or LOD slot past the fourth",
    );
}

/// Read record `i` of the part array `parts`; a missing array or a part past it halts.
fn read_part<R>(
    c: &mut Cpu,
    entry: u32,
    parts: u32,
    i: u32,
    f: impl FnOnce(&ModelPart) -> R,
) -> Option<R> {
    let r = read_record::<ModelPart, _>(c, parts, i, f);
    if r.is_none() {
        halt_part(c, entry);
    }
    r
}

/// Change record `i` of the part array `parts`; a missing array or a part past it halts.
fn with_part<R>(
    c: &mut Cpu,
    entry: u32,
    parts: u32,
    i: u32,
    f: impl FnOnce(&mut ModelPart) -> R,
) -> Option<R> {
    let r = with_record::<ModelPart, _>(c, parts, i, f);
    if r.is_none() {
        halt_part(c, entry);
    }
    r
}

/// The part's `used` flag of LOD slot `channel`, or of all four when `channel` is negative;
/// `false` for a slot past the fourth.
fn mark_lods(p: &mut ModelPart, channel: u32, used: u32) -> bool {
    if (channel as i32) < 0 {
        for l in p.lods.iter_mut() {
            l.used = used;
        }
        true
    } else if let Some(l) = p.lods.get_mut(channel as usize) {
        l.used = used;
        true
    } else {
        false
    }
}

/// [`mark_lods`] on record `i` of `parts`; halts for a missing part or a slot past the fourth.
fn mark_part(c: &mut Cpu, entry: u32, parts: u32, i: u32, channel: u32, used: u32) {
    if with_part(c, entry, parts, i, |p| mark_lods(p, channel, used)) == Some(false) {
        halt_part(c, entry);
    }
}

/// The part record of part number `part` as (the part array, the index into it): `None` when
/// the number is above the maximum, the part table is missing or the part is unloaded (negative
/// index); a part table in no live block halts (`entry` names the caller).
fn part_entry(c: &mut Cpu, entry: u32, this: u32, part: u32) -> Option<(u32, u32)> {
    let (max, table, parts) = read_model(c, this, |m| (m.max_part_index, m.part_index, m.parts));
    if max < part as i32 {
        return None;
    }
    if table == 0 {
        return None;
    }
    let Some(index) = part_slot(c, table, part) else {
        halt_part(c, entry);
        return None;
    };
    if index < 0 {
        return None;
    }
    Some((parts, index as u32))
}

/// `int compareAnimModelPartIds(void* a, void* b)` (0x30db90, `RiderModel_CompareInt`):
/// `*a - *b`.
pub fn rider_model_compare_int(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let x = rd32(c, a);
    let y = rd32(c, b);
    x.wrapping_sub(y)
}

/// `void cAnimModel::setScale(float length, float width)` (0x30dba0, `RiderModel_SetColorScale`):
/// the scale vector `(length, width, width, 1)`.
pub fn rider_model_set_color_scale(c: &mut Cpu, this: u32, length: FpuF32, width: FpuF32) {
    with_model(c, this, |m| {
        m.scale = [
            length.to_f32(),
            width.to_f32(),
            width.to_f32(),
            FpuF32::ONE.to_f32(),
        ];
    });
}

/// `void cAnimModel::enablePart(int i, int channel)` (0x30e9e0, `RiderModel_ShowPart`): OR the
/// part's mask into the model's and mark its LOD slot `channel` used (all four when negative).
pub fn rider_model_show_part(c: &mut Cpu, this: u32, part: u32, channel: u32) {
    const ENTRY: u32 = 0x0030_e9e0;
    let Some((parts, i)) = part_entry(c, ENTRY, this, part) else {
        return;
    };
    let Some(part_mask) = read_part(c, ENTRY, parts, i, |p| p.mask) else {
        return;
    };
    with_model(c, this, |m| m.mask |= part_mask);
    mark_part(c, ENTRY, parts, i, channel, 1);
}

/// `void cAnimModel::disablePart(int i, int channel)` (0x30ea80, `RiderModel_HidePart`): clear the
/// part's mask bits from the model's and the LOD slot's used flag (all four when negative); a
/// single slot keeps the mask when another slot of the part is still used.
pub fn rider_model_hide_part(c: &mut Cpu, this: u32, part: u32, channel: u32) {
    const ENTRY: u32 = 0x0030_ea80;
    let Some((parts, i)) = part_entry(c, ENTRY, this, part) else {
        return;
    };
    let Some(part_mask) = read_part(c, ENTRY, parts, i, |p| p.mask) else {
        return;
    };
    with_model(c, this, |m| m.mask &= !part_mask);
    mark_part(c, ENTRY, parts, i, channel, 0);
    if (channel as i32) >= 0 {
        let Some(any) = read_part(c, ENTRY, parts, i, |p| p.lods.iter().any(|l| l.used != 0))
        else {
            return;
        };
        if any {
            with_model(c, this, |m| m.mask |= part_mask);
        }
    }
}

/// `void cAnimModel::disableAllParts()` (0x30eb60, `RiderModel_HideAllParts`): clear every LOD
/// slot of every part and the model's mask.
pub fn rider_model_hide_all_parts(c: &mut Cpu, this: u32) {
    const ENTRY: u32 = 0x0030_eb60;
    let (count, parts) = read_model(c, this, |m| (m.num_parts, m.parts));
    for j in 0..count.max(0) as u32 {
        if with_part(c, ENTRY, parts, j, |p| mark_lods(p, u32::MAX, 0)).is_none() {
            return;
        }
    }
    with_model(c, this, |m| m.mask = 0);
}

/// `int cAnimModel::isPartEnabled(int i, int channel)` (0x30ebc0, `RiderModel_IsPartVisible`):
/// the used flag of the part's LOD slot, 0 for a missing part.
pub fn rider_model_is_part_visible(c: &mut Cpu, this: u32, part: u32, channel: u32) -> u32 {
    const ENTRY: u32 = 0x0030_ebc0;
    let Some((parts, i)) = part_entry(c, ENTRY, this, part) else {
        return 0;
    };
    match read_part(c, ENTRY, parts, i, |p| {
        p.lods.get(channel as usize).map(|l| l.used)
    }) {
        Some(Some(used)) => used,
        Some(None) => {
            halt_part(c, ENTRY);
            0
        }
        None => 0,
    }
}

/// `void cAnimModel::setModelPartVariant(int i, int variant)` (0x30ec18,
/// `RiderModel_ShowPartVariant`): make `variant` the part's current variant, enable the part and
/// mark all four LOD slots used.
pub fn rider_model_show_part_variant(c: &mut Cpu, this: u32, part: u32, variant: u32) {
    const ENTRY: u32 = 0x0030_ec18;
    let Some((parts, i)) = part_entry(c, ENTRY, this, part) else {
        return;
    };
    let Some(part_mask) = with_part(c, ENTRY, parts, i, |p| {
        p.ref_index = variant as i32;
        mark_lods(p, u32::MAX, 1);
        p.mask
    }) else {
        return;
    };
    with_model(c, this, |m| m.mask |= part_mask);
}

/// `void cAnimModel::addAnimMinPart(int i)` (0x30eca0, `RiderModel_LockPart`): OR the mask of
/// part `partIndex[i]` into the animation minimum parts mask (no range check).
pub fn rider_model_lock_part(c: &mut Cpu, this: u32, part: u32) {
    const ENTRY: u32 = 0x0030_eca0;
    let (table, parts) = read_model(c, this, |m| (m.part_index, m.parts));
    let Some(index) = part_slot(c, table, part) else {
        halt_part(c, ENTRY);
        return;
    };
    let Some(part_mask) = read_part(c, ENTRY, parts, index as u32, |p| p.mask) else {
        return;
    };
    with_model(c, this, |m| m.anim_min_parts_mask |= part_mask);
}

// --- Replay state. -----------------------------------------------------------------------------

/// The stream transfer both replay functions share: the bone array (`bones`, `numBones << 5`
/// bytes) handed to the stream's vtable slot at `slot` (`{ i16 delta; i16; u32 fn }`; the
/// function pointer also stays in `a3`, as the old bodies call it).
fn transfer_bones(c: &mut Cpu, this: u32, stream: u32, slot: u32) -> R<()> {
    let vt = rd32(c, stream);
    let (num_bones, bones) = read_model(c, this, |m| (m.num_bones as u32, m.bones));
    let size = num_bones << 5;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd32(c, vt.wrapping_add(slot + 4));
    // The stream reads or writes the skeleton block as guest bytes: write the typed view back
    // and drop it first (the next typed access loads the block again).
    c.release_object(bones);
    call(c, f, &[stream.wrapping_add(delta), bones, size, f])?;
    Ok(())
}

/// `void cAnimModel::readFromReplayFrame(cStream* stream)` (0x310ee0, `RiderModel_LoadState`):
/// the stream's slot 2 reads the bones.
pub fn rider_model_load_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    transfer_bones(c, this, stream, 0x10)
}

/// `void cAnimModel::writeToReplayFrame(cStream* stream)` (0x310ea8, `RiderModel_SaveState`): the
/// stream's slot 1 writes the bones.
pub fn rider_model_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    transfer_bones(c, this, stream, 0x8)
}

// --- Animation data base and ADF data source. ----------------------------------------------------

/// `void cAnimDataBase::initChanCache()` (0x3110d0, `AnimDataBase_ResetChanCacheTable`): clear
/// the two 48-entry cache tables.
pub fn anim_data_base_reset_chan_cache_table(c: &mut Cpu) {
    for i in 0..CHAN_CACHE_WORDS {
        wr32(c, CHAN_CACHE + 4 * i, 0);
        wr32(c, CHAN_CACHE_LRU + 4 * i, 0);
    }
}

/// `cAnimDataBase::cAnimDataBase()` (0x311048, `AnimDataBase_ctor`): register the object in the
/// global at `gp + 0xd08`, clear its 0x3fc bytes and reset the channel caches.
pub fn anim_data_base_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    let at = gp(c, ANIM_DBS_GP);
    wr32(c, at, this);
    call(c, MEMSET, &[this, 0, DB_SIZE])?;
    c.object::<AnimDataBase>(this);
    call(c, RESET_CHAN_CACHE, &[this])?;
    Ok(this)
}

/// `cAnimDataBase::~cAnimDataBase(int flags)` (0x311088, `AnimDataBase_dtor`): clear the global
/// at `gp + 0xd08`, purge the channel caches and, when `flags & 1`, delete `this`.
pub fn anim_data_base_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let at = gp(c, ANIM_DBS_GP);
    wr32(c, at, 0);
    call(c, FREE_CHAN_CACHES, &[this, flags])?;
    if flags & 1 != 0 {
        call(c, BUILTIN_DELETE, &[this])?;
    }
    Ok(())
}

/// `void cAdfDataSource::populateFromData(tAdfArchive* data)` (0x311290,
/// `AdfDataSource_SetData`): publish the archive and its four sections.
pub fn adf_data_source_set_data(c: &mut Cpu, this: u32, src: u32) {
    let chunks = rd32(c, src.wrapping_add(4));
    let tags = rd32(c, src.wrapping_add(8));
    let channels = rd32(c, src.wrapping_add(0xc));
    with_source(c, this, |s| {
        s.archive = src;
        s.anims = src.wrapping_add(0x10);
        s.chunks = src.wrapping_add(chunks);
        s.tags = src.wrapping_add(tags);
        s.channel_data = src.wrapping_add(channels);
    });
}

/// `cAdfDataSource::~cAdfDataSource(int flags)` (0x3112c8, `AdfDataSource_dtor`): free the loaded
/// data and, when `flags & 1`, delete `this`.
pub fn adf_data_source_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let data = read_source(c, this, |s| s.data);
    if data != 0 {
        call(c, EA_MEM_FREE, &[data, flags])?;
    }
    if flags & 1 != 0 {
        call(c, BUILTIN_DELETE, &[this])?;
    }
    Ok(())
}

/// `void AnimDataBase_SampleChannel(db, out, anim, channel, firstCurve, maxCurves)` (0x311318,
/// `cAdfDataSource_getFramePartData`): sample one channel of the anim (`anim + 0`: clip
/// `<< 8 | bank`, `anim + 4`: the time in seconds) at 30 frames per second, clamped to the last
/// frame. The clip is stored in chunks; the chunk's channel is taken from the part's decode
/// cache (moving its node to the most-recently-used end) or decoded into the least recently
/// used node, then its curves `firstCurve..` (at most `maxCurves` and the chunk's curve count)
/// are evaluated into `out` at the frame within the chunk.
pub fn anim_data_base_sample_channel(
    c: &mut Cpu,
    db: u32,
    out: u32,
    anim: u32,
    channel: u32,
    first: u32,
    max: u32,
) -> R<()> {
    const FPS: FpuF32 = FpuF32(0x41f0_0000); // 30.0
    let anim_word = rd32(c, anim);
    let clips = read_source(c, db, |s| s.anims);
    let time = rdf(c, anim + ST_TIME);
    let clip = clips.wrapping_add((anim_word >> 8).wrapping_mul(AH_SIZE));
    let mut frame = time * FPS;
    let last = (c.lhu(clip + AH_NUM_FRAMES) as u32).wrapping_sub(1);
    let last_f = FpuF32::from_i32(last as i32);
    let past_end = last_f.le(frame);
    // (chunks per part, chunk, frames per chunk)
    let (chunks, chunk, chunk_len) = if !past_end {
        let len = c.lhu(clip + AH_FRAMES_PER_CHUNK) as u32;
        let whole = frame.to_i32() as u32;
        let (q, _) = crate::abi::div(c, whole, len.wrapping_sub(1));
        (c.lhu(clip + AH_CHUNKS_PER_PART) as u32, q, len)
    } else {
        let chunks = c.lhu(clip + AH_CHUNKS_PER_PART) as u32;
        frame = last_f;
        (
            chunks,
            chunks.wrapping_sub(1),
            c.lhu(clip + AH_FRAMES_PER_CHUNK) as u32,
        )
    };
    let row = channel.wrapping_mul(chunks);
    let first_chunk = rd32(c, clip + AH_CHUNK_INDEX);
    let table = read_source(c, db, |s| s.chunks);
    let start = chunk.wrapping_mul(chunk_len.wrapping_sub(1));
    let desc = table
        .wrapping_add(first_chunk << 3)
        .wrapping_add(row << 3)
        .wrapping_add(chunk << 3);
    let data = read_source(c, db, |s| s.channel_data);
    let start_f = FpuF32::from_i32(start as i32);
    let src = data.wrapping_add(rd32(c, desc));
    let slot = c.lbu(desc + AC_CACHE_SLOT) as u32;
    let bank = c.lbu(desc + AC_PART_ID) as u32;
    let curves = c.lbu(src) as u32;
    frame = frame - start_f;
    let limit = if (curves as i32) < (max as i32) {
        curves
    } else {
        max
    };
    let pool_at = CHAN_CACHE.wrapping_add(bank << 2);
    let head_at = CHAN_CACHE_LRU.wrapping_add(bank << 2);
    let node = if slot != 0xff {
        // cached: move the node to the most-recently-used end (just before the head), unless it
        // is there already
        let pool = rd32(c, pool_at);
        let head = rd32(c, head_at);
        let node = pool.wrapping_add(slot.wrapping_mul(CN_SIZE));
        if node == head {
            let next = read_chan_node(c, node, |n| n.next);
            wr32(c, head_at, next);
        } else {
            let tail = read_chan_node(c, head, |n| n.prev);
            if tail != node {
                let (prev, next) = read_chan_node(c, node, |n| (n.prev, n.next));
                with_chan_node(c, prev, |n| n.next = next);
                let (prev, next) = read_chan_node(c, node, |n| (n.prev, n.next));
                with_chan_node(c, next, |n| n.prev = prev);
                let head = rd32(c, head_at);
                let tail = read_chan_node(c, head, |n| n.prev);
                with_chan_node(c, node, |n| {
                    n.prev = tail;
                    n.next = head;
                });
                let tail = read_chan_node(c, head, |n| n.prev);
                with_chan_node(c, tail, |n| n.next = node);
                with_chan_node(c, head, |n| n.prev = node);
            }
        }
        node
    } else {
        // not cached: take the least recently used node (the head) and decode the chunk into it
        let mut node = rd32(c, head_at);
        let mut new_slot = None;
        if node == 0 {
            node = call(c, ALLOC_CHAN_CACHE, &[bank, curves])?;
        } else {
            let owner = read_chan_node(c, node, |n| n.anim_chunk);
            if owner != 0 {
                // evict: the old owner loses its slot
                new_slot = Some(c.lbu(owner.wrapping_add(AC_CACHE_SLOT)) as u32);
                c.sb(owner.wrapping_add(AC_CACHE_SLOT), slot as u64);
            }
        }
        let new_slot = match new_slot {
            Some(s) => s,
            None => {
                // (node - pool) / 0x24, by the multiplicative inverse of 9
                let pool = rd32(c, pool_at);
                let scaled = node.wrapping_sub(pool).wrapping_mul(0x38e3_8e39);
                ((scaled as i32) >> 2) as u32
            }
        };
        c.sb(desc + AC_CACHE_SLOT, new_slot as u64);
        let next = with_chan_node(c, node, |n| {
            n.anim_chunk = desc;
            n.next
        });
        wr32(c, head_at, next);
        let data = read_source(c, db, |s| s.channel_data);
        let offset = rd32(c, desc);
        let frames = c.lhu(desc + AC_NUM_FRAMES) as u32;
        call(
            c,
            DECODE_CHAN_CACHE,
            &[node + CN_ACCESS, data.wrapping_add(offset), frames, data],
        )?;
        node
    };
    c.f[12] = frame.0;
    call(c, EVAL_CHAN_CURVES, &[node + CN_ACCESS, first, limit, out])?;
    Ok(())
}

// --- VU0 and MMI building blocks of the part sampler. ----------------------------------------------

/// The first half of the VU0 outer product (`OPMULA.xyz`): `(a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmula(a: Lanes, b: Lanes) -> [VuF32; 3] {
    [a[1] * b[2], a[2] * b[0], a[0] * b[1]]
}

/// The second half (`OPMSUB.xyz`): `acc - (a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmsub(acc: [VuF32; 3], a: Lanes, b: Lanes) -> [VuF32; 3] {
    [
        VuF32::msub(acc[0], a[1], b[2]),
        VuF32::msub(acc[1], a[2], b[0]),
        VuF32::msub(acc[2], a[0], b[1]),
    ]
}

/// The vector `v` rotated by the quaternion `q` (`v + 2 q.w (q x v) + 2 q x (q x v)`, through
/// two cross products and the accumulator), `w` = 0.
fn rotate_by_quat(q: Lanes, v: Lanes) -> Lanes {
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

/// A root bone's position in the state's frame: a direction (`w == 0`) is only rotated by the root
/// rotation, a point is taken relative to the origin, rotated and offset by the root position.
fn position_to_root_frame(c: &mut Cpu, st: u32, p: Lanes) -> Lanes {
    let rot = rd_lanes(c, st + ST_ROOT_ROT);
    if FpuF32(p[3].0).eq_s(FpuF32::ZERO) {
        rotate_by_quat(rot, p)
    } else {
        let origin = rd_lanes(c, ROOT_ORIGIN);
        let d = [
            p[0] - origin[0],
            p[1] - origin[1],
            p[2] - origin[2],
            p[3] - origin[3],
        ];
        let r = rotate_by_quat(rot, d);
        let root = rd_lanes(c, st + ST_ROOT_POS);
        [
            r[0] + root[0],
            r[1] + root[1],
            r[2] + root[2],
            r[3] + root[3],
        ]
    }
}

/// A root bone's rotation in the state's frame: the quaternion product `root * q`.
fn rotation_to_root_frame(c: &mut Cpu, st: u32, q: Lanes) -> Lanes {
    let r = rd_lanes(c, st + ST_ROOT_ROT);
    let one = VuF32::ONE;
    let prod = [r[0] * q[0], r[1] * q[1], r[2] * q[2], r[3] * q[3]];
    let cross = opmsub(opmula(r, q), q, r);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = r[i] * q[3];
        let acc = VuF32::madd(acc, q[i], r[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// One lane of the quaternion completion: the pair `(A, B)` the MMI/VU0 sequence builds from a
/// sampled component `v`. The integer part of `v` (rounded toward zero, minus one for values
/// at or below zero) picks, through its low two bits, whether the lane takes the value or its
/// negation, and the remainder is folded into `[0, 2)`; `A` is `+-t` and `B` is
/// `+-sqrt(1 - t^2)` with `t = (r - 1) * (r - 2)`.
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

/// The unit quaternion of a sampled vector part (`x`, `y`, `z`): `(B.x, A.x*A.y*B.z, A.x*B.y,
/// A.x*A.y*A.z)` of the lane pairs.
fn quat_from_vector_part(v: [u32; 3]) -> [FpuF32; 4] {
    let (ax, bx) = quat_lane(v[0]);
    let (ay, by) = quat_lane(v[1]);
    let (az, bz) = quat_lane(v[2]);
    let axy = FpuF32(ax) * FpuF32(ay);
    [
        FpuF32(bx),
        axy * FpuF32(bz),
        FpuF32(ax) * FpuF32(by),
        axy * FpuF32(az),
    ]
}

/// `Xform* RiderModel_SamplePartTransform(Xform* out, RiderModel* model, AnimState* st, int part)`
/// (0x30ecd8): find the channel of the state's clip that animates `part` (the first one whose
/// first chunk carries that part id) and sample its bone's position (3 curves, `w` = 1,
/// scaled by the bone's scale when the state's alt flag is set) and rotation (3 curves, completed
/// to a unit quaternion whose axes are remapped when the alt flag is set). A root bone (parent
/// -1) is moved into the state's root frame. With no matching channel the result is the
/// identity transform. Returns `out` (position at `+0`, rotation at `+0x10`).
pub fn rider_model_sample_part_transform(
    c: &mut Cpu,
    out: u32,
    model: u32,
    st: u32,
    part: u32,
) -> R<u32> {
    let dbs_at = gp(c, ANIM_DBS_GP);
    let dbs = rd32(c, dbs_at);
    let word = rd32(c, st);
    let db = data_source(c, dbs, word & 0xff);
    let anims = read_source(c, db, |s| s.anims);
    let clip = anims.wrapping_add((word >> 8).wrapping_mul(AH_SIZE));
    let channels = c.lhu(clip + AH_NUM_PARTS) as u32;
    let mut found = None;
    if channels != 0 {
        let mut ch = 0u32;
        loop {
            let word = rd32(c, st);
            let db = data_source(c, dbs, word & 0xff);
            let (anims, chunks) = read_source(c, db, |s| (s.anims, s.chunks));
            let clip = anims.wrapping_add((word >> 8).wrapping_mul(AH_SIZE));
            let per_part = c.lhu(clip + AH_CHUNKS_PER_PART) as u32;
            let first = rd32(c, clip + AH_CHUNK_INDEX);
            let desc = first
                .wrapping_add(ch.wrapping_mul(per_part))
                .wrapping_shl(3)
                .wrapping_add(chunks);
            let id = c.lbu(desc + AC_PART_ID);
            if id == part as i32 as i64 as u64 {
                found = Some(ch);
                break;
            }
            ch += 1;
            if (ch as i32) >= (channels as i32) {
                break;
            }
        }
    }
    let Some(ch) = found else {
        // no channel animates the part: the identity transform
        for i in 0..8 {
            let w = rd32(c, IDENTITY_XF + 4 * i);
            wr32(c, out + 4 * i, w);
        }
        return Ok(out);
    };
    // The bone of the part and its curve slots.
    let (part_table, parts, curve_base) =
        read_model(c, model, |m| (m.part_index, m.parts, m.bone_channel_index));
    let Some(bone_index) = part_slot(c, part_table, part) else {
        halt_part(c, 0x0030_ecd8);
        return Ok(out);
    };
    let Some((info, slot)) = read_part(c, 0x0030_ecd8, parts, bone_index as u32, |p| {
        (p.bone_names, p.first_bone as u32)
    }) else {
        return Ok(out);
    };
    let alt = rd32(c, st + ST_ALT);
    let slot_at = if alt != 0 {
        let alt_slot = c.lh(info + BN_ALT_SLOT) as u32;
        curve_base.wrapping_add(alt_slot.wrapping_add(slot) << 2)
    } else {
        curve_base.wrapping_add(slot << 2)
    };
    // The position: sampled from the curve slot's first curve onward.
    let at_idx = slot_at.wrapping_sub(curve_base) >> 2;
    let Some((first_curve, slot_base)) = c
        .read_array::<BoneChannelIndex, _>(curve_base, |t| Some((t.get(at_idx)?, t.get(slot)?)))
        .flatten()
    else {
        (c.hooks.fatal)(
            c,
            0x0030_ecd8,
            "RiderModel_SamplePartTransform: bone channel offsets out of their block",
        );
        return Ok(out);
    };
    let first = first_curve.wrapping_sub(slot_base);
    // `SampleChannel(db, out, st, channel, first, 3)` into a lent, zeroed quadword: its four
    // words.
    let sample = |c: &mut Cpu, first: u32| -> R<[u32; 4]> {
        let bank = c.lbu(st) as u32;
        let state_db = data_source(c, dbs, bank);
        lend(c, 0x10, |c, at| {
            for i in 0..4 {
                wr32(c, at + 4 * i, 0);
            }
            call(c, SAMPLE_CHANNEL, &[state_db, at, st, ch, first, 3])?;
            Ok(std::array::from_fn(|i| rd32(c, at + 4 * i as u32)))
        })
    };
    let pos = sample(c, first)?;
    let mut p = [VuF32(pos[0]), VuF32(pos[1]), VuF32(pos[2]), VuF32::ONE];
    if rd32(c, st + ST_ALT) != 0 {
        let scale = info.wrapping_add(BN_SCALE);
        for (i, l) in p.iter_mut().enumerate() {
            let s = rdf(c, scale + 4 * i as u32);
            *l = VuF32((FpuF32(l.0) * s).0);
        }
    }
    let root = (c.lh(info + BN_PARENT) as u16) == 0xffff;
    if root {
        p = position_to_root_frame(c, st, p);
    }
    // The rotation: the next three curves, completed to a unit quaternion.
    let rot = sample(c, first.wrapping_add(3))?;
    let mut q = quat_from_vector_part([rot[0], rot[1], rot[2]]);
    if rd32(c, st + ST_ALT) != 0 {
        // The axis remap: component `sel` of the quaternion, or the negated component
        // `sel - 4`, for the selectors at +0x1b, +0x18, +0x19, +0x1a. The old body kept the
        // quaternion on its stack before the sampled position and rotation, so a selector past
        // 7 reads those words; past 15 it reads stack words no port has.
        let words: [u32; 12] = std::array::from_fn(|i| match i {
            0..4 => q[i].0,
            4..8 => pos[i - 4],
            _ => rot[i - 8],
        });
        let pick = |c: &mut Cpu, field: u32| -> FpuF32 {
            let sel = c.lbu(info + BN_AXIS + field) as u32;
            let (index, negate) = if sel < 4 {
                (sel, false)
            } else {
                (sel - 4, true)
            };
            let Some(&w) = words.get(index as usize) else {
                (c.hooks.fatal)(
                    c,
                    0x0030_ecd8,
                    "RiderModel_SamplePartTransform: axis selector past the sampled words",
                );
                return FpuF32::ZERO;
            };
            if negate { -FpuF32(w) } else { FpuF32(w) }
        };
        let w = pick(c, 3);
        let x = pick(c, 0);
        let y = pick(c, 1);
        let z = pick(c, 2);
        q = [x, y, z, w];
    }
    let parent = c.lh(info + BN_PARENT) as u16;
    let mut ql = [VuF32(q[0].0), VuF32(q[1].0), VuF32(q[2].0), VuF32(q[3].0)];
    if parent == 0xffff {
        ql = rotation_to_root_frame(c, st, ql);
    }
    wr_lanes(c, out, p);
    wr_lanes(c, out + 0x10, ql);
    Ok(out)
}

// --- Rendering. ------------------------------------------------------------------------------

/// `out = lhs * rhs` for two 4x4 matrices through VU0 (each row of `rhs` is a combination of the
/// rows of `lhs`: `MULA`, two `MADDA`, `MADD`).
fn mat_mul(c: &mut Cpu, lhs: &BoneMatrix, rhs: u32, out: u32) {
    let rows = |i: usize| -> Lanes { std::array::from_fn(|j| VuF32(lhs[4 * i + j])) };
    let l = [rows(0), rows(1), rows(2), rows(3)];
    let r = [
        rd_lanes(c, rhs),
        rd_lanes(c, rhs.wrapping_add(0x10)),
        rd_lanes(c, rhs.wrapping_add(0x20)),
        rd_lanes(c, rhs.wrapping_add(0x30)),
    ];
    for (k, b) in r.iter().enumerate() {
        wr_lanes(c, out.wrapping_add(0x10 * k as u32), combine_rows(&l, *b));
    }
}

/// What differs between the model pass and the shadow pass.
struct Kind {
    /// The entry address (for a halt message).
    entry: u32,
    /// The `gp` offset of the first-use flag.
    once: u32,
    /// The model's bone matrix table the bones are concatenated from.
    table: u32,
    /// The matrix array the pass fills and hands to the renderer.
    mats: u32,
    /// The vtable slot of the part draw.
    draw: u32,
    shadow: bool,
}

const RENDER: Kind = Kind {
    entry: 0x0031_0640,
    once: 0x2858,
    table: MODEL_SKEL_SCALED,
    mats: MATS_RENDER,
    draw: VT_DRAW,
    shadow: false,
};

const SHADOW: Kind = Kind {
    entry: 0x0031_0948,
    once: 0x285c,
    table: MODEL_SKEL,
    mats: MATS_SHADOW,
    draw: VT_DRAW_SHADOW,
    shadow: true,
};

/// The vtable call that fills the blended matrices of a LOD: `ctx->vt[111](mats, 0, table,
/// entries)`.
fn blend_matrices(c: &mut Cpu, ctx: u32, mats: u32, table: u32, entries: u32) -> R<()> {
    let vt = rd32(c, ctx + CTX_VTABLE);
    let this = ctx.wrapping_add(c.lh(vt + VT_MATRICES) as u32);
    let f = rd32(c, vt + VT_MATRICES + 4);
    call(c, f, &[this, mats, 0, table, entries, 0])?;
    Ok(())
}

/// One part to draw: the reference's part block and data, and the part's board id (which picks
/// the pass's first argument).
struct Draw {
    id: u32,
    part: u32,
    data: u32,
}

/// The vtable call that draws one part: the board part id picks the model pass's first argument
/// (`x`), the others the second (`y`); the model pass also passes the scale's y in `f12`.
fn draw_part(c: &mut Cpu, k: &Kind, model: u32, ctx: u32, d: &Draw, x: u32, y: u32) -> R<()> {
    let vt = rd32(c, ctx + CTX_VTABLE);
    let this = ctx.wrapping_add(c.lh(vt + k.draw) as u32);
    let f = rd32(c, vt + k.draw + 4);
    let use_x = if k.shadow {
        d.id.wrapping_sub(1) < 2
    } else {
        d.id == 2
    };
    if !k.shadow {
        c.f[12] = read_model(c, model, |m| m.scale[1].to_bits());
    }
    call(c, f, &[this, d.part, d.data, if use_x { x } else { y }, 0])?;
    Ok(())
}

/// The LOD slot `lod` of record `i` of the part array `parts` as (used, refs, the record's
/// `refIndex`, the part's id); a missing array, a part past it or a LOD past the fourth halts.
fn part_lod(
    c: &mut Cpu,
    entry: u32,
    parts: u32,
    i: u32,
    lod: u32,
) -> Option<(bool, u32, i32, u32)> {
    match read_part(c, entry, parts, i, |p| {
        p.lods
            .get(lod as usize)
            .map(|l| (l.used != 0, l.refs, p.ref_index, p.id as u32))
    })? {
        Some(v) => Some(v),
        None => {
            halt_part(c, entry);
            None
        }
    }
}

/// Reference `index` of the LOD refs at `refs`: (part header, data, blend entries, blend table);
/// a missing array or a reference past it halts.
fn lod_ref(c: &mut Cpu, entry: u32, refs: u32, index: u32) -> Option<(u32, u32, u32, u32)> {
    let r = read_record::<LodRef, _>(c, refs, index, |r| {
        (r.part, r.data, r.blend_entries as u32, r.blend_table)
    });
    if r.is_none() {
        (c.hooks.fatal)(
            c,
            entry,
            "cAnimModel render: LOD refs missing or reference past its block",
        );
    }
    r
}

/// `void cAnimModel::render(int lod, int x, int y)` / `rendershadow` (0x310640 / 0x310948):
/// concatenate the per-bone matrices into the pass's array, then either draw every part with its
/// own LOD reference (`AllowVariance`: `refs[refIndex]`, a matrix fill per part) or fill the
/// LOD's matrices once and draw the parts with the first reference of their LOD.
fn render_impl(c: &mut Cpu, model: u32, lod: u32, x: u32, y: u32, k: &Kind) -> R<()> {
    let once_at = gp(c, k.once);
    let once = rd32(c, once_at);
    let ctx_at = gp(c, CTX_PTR);
    let ctx = rd32(c, ctx_at);
    if once == 0 {
        wr32(c, once_at, 1);
    }
    // The bone matrices.
    let (bones, inv_default) = read_model(c, model, |m| (m.num_bones, m.inv_default_matrices));
    for i in 0..bones.max(0) as u32 {
        // The bone's matrix of the model's typed `SkelMatrices` array (read, never adopted).
        let Some(a) = skel_matrix(c, model, k.table, i) else {
            (c.hooks.fatal)(
                c,
                k.entry,
                "RiderModel_Render: bone matrix array missing or bone past its block",
            );
            return Ok(());
        };
        mat_mul(
            c,
            &a,
            inv_default.wrapping_add(i << 6),
            k.mats.wrapping_add(i << 6),
        );
    }
    let (allow, count, mut parts) =
        read_model(c, model, |m| (m.allow_variance, m.num_parts, m.parts));
    if allow != 0 {
        // Every part with its own reference.
        let mut count = count;
        let mut i = 0u32;
        while (i as i32) < count {
            let Some((used, refs, ref_index, _)) = part_lod(c, k.entry, parts, i, lod) else {
                return Ok(());
            };
            if used {
                let Some((ref_part, _, entries, table)) =
                    lod_ref(c, k.entry, refs, ref_index as u32)
                else {
                    return Ok(());
                };
                if ref_part != 0 {
                    blend_matrices(c, ctx, k.mats, table, entries)?;
                    parts = read_model(c, model, |m| m.parts);
                    let Some((_, _, _, id)) = part_lod(c, k.entry, parts, i, lod) else {
                        return Ok(());
                    };
                    let Some((_, data, _, _)) = lod_ref(c, k.entry, refs, ref_index as u32) else {
                        return Ok(());
                    };
                    let d = Draw {
                        id,
                        part: ref_part,
                        data,
                    };
                    draw_part(c, k, model, ctx, &d, x, y)?;
                }
            }
            (count, parts) = read_model(c, model, |m| (m.num_parts, m.parts));
            i += 1;
        }
        return Ok(());
    }
    // One matrix set for the whole LOD.
    let Some((entries, table)) = read_model(c, model, |m| {
        m.lod_info.get(lod as usize).map(|e| (e[0], e[1]))
    }) else {
        halt_part(c, k.entry);
        return Ok(());
    };
    blend_matrices(c, ctx, k.mats, table, entries)?;
    let (mut count, mut parts) = read_model(c, model, |m| (m.num_parts, m.parts));
    let mut i = 0u32;
    while (i as i32) < count {
        let Some((used, refs, _, id)) = part_lod(c, k.entry, parts, i, lod) else {
            return Ok(());
        };
        if used {
            let Some((ref_part, data, _, _)) = lod_ref(c, k.entry, refs, 0) else {
                return Ok(());
            };
            if ref_part != 0 {
                let d = Draw {
                    id,
                    part: ref_part,
                    data,
                };
                draw_part(c, k, model, ctx, &d, x, y)?;
            }
        }
        (count, parts) = read_model(c, model, |m| (m.num_parts, m.parts));
        i += 1;
    }
    Ok(())
}

/// `void cAnimModel::render(int lod, int x, int y)` (0x310640, `RiderModel_Render`).
pub fn rider_model_render(c: &mut Cpu, model: u32, lod: u32, x: u32, y: u32) -> R<()> {
    render_impl(c, model, lod, x, y, &RENDER)
}

/// `void cAnimModel::rendershadow(int lod, int x, int y)` (0x310948, `RiderModel_RenderShadow`):
/// as `render` with the shadow bone table, matrix array and draw slot (ids 1 and 2 take `x`).
pub fn rider_model_render_shadow(c: &mut Cpu, model: u32, lod: u32, x: u32, y: u32) -> R<()> {
    render_impl(c, model, lod, x, y, &SHADOW)
}

// --- Register adapters. --------------------------------------------------------------------------

fn a_compare_int(c: &mut Cpu) {
    adapt(c, e_compare_int)
}

fn e_compare_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_model_compare_int(c, a.w(0), a.w(1))))
}

fn a_set_color_scale(c: &mut Cpu) {
    let (a, b) = (crate::abi::farg(c, 0), crate::abi::farg(c, 1));
    rider_model_set_color_scale(c, arg(c, 0), a, b);
    ret(c);
}

fn a_show_part(c: &mut Cpu) {
    adapt(c, e_show_part)
}

fn e_show_part(c: &mut Cpu, a: &Args) -> Done {
    rider_model_show_part(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_hide_part(c: &mut Cpu) {
    adapt(c, e_hide_part)
}

fn e_hide_part(c: &mut Cpu, a: &Args) -> Done {
    rider_model_hide_part(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_hide_all_parts(c: &mut Cpu) {
    adapt(c, e_hide_all_parts)
}

fn e_hide_all_parts(c: &mut Cpu, a: &Args) -> Done {
    rider_model_hide_all_parts(c, a.w(0));
    Ok(Out::VOID)
}

fn a_is_part_visible(c: &mut Cpu) {
    adapt(c, e_is_part_visible)
}

fn e_is_part_visible(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_model_is_part_visible(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_show_part_variant(c: &mut Cpu) {
    adapt(c, e_show_part_variant)
}

fn e_show_part_variant(c: &mut Cpu, a: &Args) -> Done {
    rider_model_show_part_variant(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_lock_part(c: &mut Cpu) {
    adapt(c, e_lock_part)
}

fn e_lock_part(c: &mut Cpu, a: &Args) -> Done {
    rider_model_lock_part(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_load_state(c: &mut Cpu) {
    adapt(c, e_load_state)
}

fn e_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_load_state(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_save_state(c: &mut Cpu) {
    adapt(c, e_save_state)
}

fn e_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_save_state(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_render(c: &mut Cpu) {
    adapt(c, e_render)
}

fn e_render(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_render(c, a.w(0), a.w(1), a.w(2), a.w(3))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_render_shadow(c: &mut Cpu) {
    adapt(c, e_render_shadow)
}

fn e_render_shadow(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_render_shadow(c, a.w(0), a.w(1), a.w(2), a.w(3))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_ctor(c: &mut Cpu) {
    adapt(c, e_ctor)
}

fn e_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(anim_data_base_ctor(c, a.w(0))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_dtor(c: &mut Cpu) {
    adapt(c, e_dtor)
}

fn e_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(anim_data_base_dtor(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_reset_chan_cache_table(c: &mut Cpu) {
    adapt(c, e_reset_chan_cache_table)
}

fn e_reset_chan_cache_table(c: &mut Cpu, _: &Args) -> Done {
    anim_data_base_reset_chan_cache_table(c);
    Ok(Out::VOID)
}

fn a_adf_set_data(c: &mut Cpu) {
    adapt(c, e_adf_set_data)
}

fn e_adf_set_data(c: &mut Cpu, a: &Args) -> Done {
    adf_data_source_set_data(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_adf_dtor(c: &mut Cpu) {
    adapt(c, e_adf_dtor)
}

fn e_adf_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(adf_data_source_dtor(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_sample_channel(c: &mut Cpu) {
    adapt(c, e_sample_channel)
}

fn e_sample_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(
        anim_data_base_sample_channel(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))
            .map(|_| None)?
            .map_or(Out::VOID, Out::word),
    )
}

fn a_sample_part_transform(c: &mut Cpu) {
    adapt(c, e_sample_part_transform)
}

fn e_sample_part_transform(c: &mut Cpu, a: &Args) -> Done {
    Ok(
        rider_model_sample_part_transform(c, a.w(0), a.w(1), a.w(2), a.w(3))
            .map(Some)?
            .map_or(Out::VOID, Out::word),
    )
}

// --- List 2: model loading helpers, the bone lookups, the channel caches and the ADF constructors. -

/// `operator new(size, name, flags, extra)` (`operator_new_named`).
const OPERATOR_NEW: u32 = 0x0031_7e30;
/// `EA_MemSet(dst, value, size)`.
const MEM_FILL: u32 = 0x003e_6448;
/// `strcmp(a, b)`.
const STRCMP: u32 = 0x0041_65a8;
/// `strncmp(a, b, n)`.
const STRNCMP: u32 = 0x0041_6b18;
/// `AdfDataSource_SetData(this, archive)`.
const ADF_SET_DATA: u32 = 0x0031_1290;
/// `EAFile_LoadDecompressedThunk(name, flags)` (`FILE_loadpack`): the loaded pack.
const LOAD_PACK: u32 = 0x003e_22f0;

/// The tag strings of the allocations (`str_ModelVariant`, `str_AnimChanCache`) and the "morph"
/// token (`str_morph`).
const STR_MODEL_VARIANT: u32 = 0x0048_9c80;
const STR_ANIM_CHAN_CACHE: u32 = 0x0048_9d50;
const STR_MORPH: u32 = 0x004a_3df0;

/// The stride of a bone name record, and a hot spot (`{ x, y, z, bone }`).
const BONE_NAME_SIZE: u32 = 0x50;
const HOT_SPOT_BONE: u32 = 0xc;

/// A channel cache (`gChanCache[part]`): 20 nodes of 0x24 bytes in one block of 0x2d0 bytes.
const CHAN_CACHE_NODES: u32 = 20;
const CHAN_CACHE_BLOCK: u32 = 0x2d0;
/// Bytes of one curve element of a node's array.
const CURVE_SIZE: u32 = 0x14;

/// `void cAnimModel::addTextureFile(int item)` (0x30db70, `RiderModel_AddModelRef`): append
/// `item` to the texture file list (the old body had no bounds check; a full list halts).
pub fn rider_model_add_model_ref(c: &mut Cpu, this: u32, item: u32) {
    let full = with_model(c, this, |m| {
        let count = m.num_texture_files as u32;
        match m.texture_files.get_mut(count as usize) {
            Some(slot) => {
                *slot = item;
                m.num_texture_files = count.wrapping_add(1) as i32;
                false
            }
            None => true,
        }
    });
    if full {
        (c.hooks.fatal)(
            c,
            0x0030_db70,
            "RiderModel_AddModelRef: texture file list full",
        );
    }
}

/// `void cAnimModel::addModelPartLOD(int lod, char* part, int index)` (0x30d8b8,
/// `RiderModel_LoadVariant`): file the part header `part` (its data follows at `+0x60`) under
/// its id (the signed byte at `+0x52`). A part the model has already gets the LOD marked used
/// and `refs[index]` set; a new part first gets four zeroed reference arrays of `numLodRefs`
/// entries ("ModelVariant"), then the same, its bone names, hot spots and morph targets, their
/// counts and its reference index. The part count is not checked beyond the part array's block.
pub fn rider_model_load_variant(c: &mut Cpu, this: u32, lod: u32, part: u32, index: u32) -> R<()> {
    const ENTRY: u32 = 0x0030_d8b8;
    let data = part.wrapping_add(0x60);
    let id = c.lb(part.wrapping_add(0x52)) as u32;
    let (count, parts) = read_model(c, this, |m| (m.num_parts, m.parts));
    for i in 0..count.max(0) as u32 {
        let Some(known) = read_part(c, ENTRY, parts, i, |p| p.id as u32 == id) else {
            return Ok(());
        };
        if known {
            // known: file this LOD's reference in it
            file_ref(c, ENTRY, parts, i, lod, index, part, data);
            return Ok(());
        }
    }
    // A new part entry: four zeroed reference arrays.
    for k in 0..4usize {
        let (n, parts) = read_model(c, this, |m| (m.num_parts as u32, m.parts));
        let size = read_model(c, this, |m| (m.num_lod_refs as u32) << 4);
        let refs = call(c, OPERATOR_NEW, &[size, STR_MODEL_VARIANT, 0, 0])?;
        if with_part(c, ENTRY, parts, n, |p| p.lods[k].refs = refs).is_none() {
            return Ok(());
        }
        let (n, parts) = read_model(c, this, |m| (m.num_parts as u32, m.parts));
        let Some(refs) = read_part(c, ENTRY, parts, n, |p| p.lods[k].refs) else {
            return Ok(());
        };
        let size = read_model(c, this, |m| (m.num_lod_refs as u32) << 4);
        call(c, MEM_FILL, &[refs, 0, size])?;
    }
    let (n, parts) = read_model(c, this, |m| (m.num_parts as u32, m.parts));
    file_ref(c, ENTRY, parts, n, lod, index, part, data);
    let names = rd32(c, part + 0x18);
    let morph = rd32(c, part + 0x2c);
    let spots = rd32(c, part + 0x1c);
    let bones = c.lh(part + 0x4a) as u32;
    let hot = c.lh(part + 0x4e) as u32;
    let targs = c.lh(part + 0x50) as u32;
    let filled = with_part(c, ENTRY, parts, n, |p| {
        p.id = id as i32;
        p.bone_names = data.wrapping_add(names);
        p.morph_targ_info = data.wrapping_add(morph);
        p.hot_spots = data.wrapping_add(spots);
        p.num_bones = bones as i32;
        p.num_hot_spots = hot as i32;
        p.num_morph_targs = targs as i32;
        p.ref_index = index as i32;
    });
    if filled.is_some() {
        with_model(c, this, |m| m.num_parts = m.num_parts.wrapping_add(1));
    }
    Ok(())
}

/// Mark LOD `lod` of record `i` of `parts` used and file `part` and its `data` as reference
/// `index` of that LOD's refs; a missing array, a part or reference past its block or a LOD past
/// the fourth halts.
#[allow(clippy::too_many_arguments)]
fn file_ref(
    c: &mut Cpu,
    entry: u32,
    parts: u32,
    i: u32,
    lod: u32,
    index: u32,
    part: u32,
    data: u32,
) {
    let Some(refs) = with_part(c, entry, parts, i, |p| {
        p.lods.get_mut(lod as usize).map(|l| {
            l.used = 1;
            l.refs
        })
    }) else {
        return;
    };
    let Some(refs) = refs else {
        halt_part(c, entry);
        return;
    };
    let filed = with_record::<LodRef, _>(c, refs, index, |r| {
        r.part = part;
        r.data = data;
    });
    if filed.is_none() {
        (c.hooks.fatal)(
            c,
            entry,
            "RiderModel_LoadVariant: LOD refs missing or reference past its block",
        );
    }
}

/// `int cAnimModel::findBone(int part, const char* name)` (0x310c48, `RiderModel_FindBone`): the
/// model-wide index (`firstBone + j`) of the bone called `name` among the part's bone name
/// records, or -1. The part number goes through the part index table (no range check).
pub fn rider_model_find_bone(c: &mut Cpu, this: u32, part: u32, name: u32) -> R<u32> {
    const ENTRY: u32 = 0x0031_0c48;
    let (table, parts) = read_model(c, this, |m| (m.part_index, m.parts));
    let Some(index) = part_slot(c, table, part) else {
        halt_part(c, ENTRY);
        return Ok(u32::MAX);
    };
    let Some((names, count, first)) = read_part(c, ENTRY, parts, index as u32, |p| {
        (p.bone_names, p.num_bones, p.first_bone as u32)
    }) else {
        return Ok(u32::MAX);
    };
    for j in 0..count.max(0) as u32 {
        let at = names.wrapping_add(j.wrapping_mul(BONE_NAME_SIZE));
        if call(c, STRCMP, &[at, name])? == 0 {
            return Ok(first.wrapping_add(j));
        }
    }
    Ok(u32::MAX)
}

/// `u64 cAnimModel::getGraftMask(int part, char* names)` (0x310ce8, `RiderModel_GetBoneMask`):
/// the mask of a comma-separated list of names for one part. A name sets bit `morph + numBones`
/// when the part has a morph channel and the name is a prefix of "morph" (compared over the
/// name's own length), else bit `firstBone + j` of the first bone record whose full name it
/// is; unknown names add nothing. 0 for a part past the maximum or without an entry.
pub fn rider_model_get_bone_mask(c: &mut Cpu, this: u32, part: u32, names: u32) -> R<u64> {
    const ENTRY: u32 = 0x0031_0ce8;
    let Some((parts, index)) = part_entry(c, ENTRY, this, part) else {
        return Ok(0);
    };
    let Some((morph, list, num, first)) = read_part(c, ENTRY, parts, index, |p| {
        (
            p.morph_index as u32,
            p.bone_names,
            p.num_bones,
            p.first_bone as u32,
        )
    }) else {
        return Ok(0);
    };
    let mut mask = 0u64;
    let mut token = names;
    if c.lb(token) as u8 == 0 {
        return Ok(0);
    }
    loop {
        // The end of the token: the NUL or the comma.
        let mut end = token;
        loop {
            let ch = c.lb(end) as u8;
            if ch == 0 || ch == b',' {
                break;
            }
            end = end.wrapping_add(1);
        }
        let len = end.wrapping_sub(token);
        let mut found = false;
        if (morph as i32) >= 0 && call(c, STRNCMP, &[token, STR_MORPH, len])? == 0 {
            let bones = read_model(c, this, |m| m.num_bones as u32);
            mask |= 1u64 << (morph.wrapping_add(bones) & 63);
            found = true;
        }
        if !found {
            let mut at = list;
            let mut j = 0u32;
            while (j as i32) < num {
                let r = call(c, STRNCMP, &[at, token, len])?;
                let tail = list
                    .wrapping_add(len)
                    .wrapping_add(j.wrapping_mul(BONE_NAME_SIZE));
                if r == 0 && c.lb(tail) as u8 == 0 {
                    mask |= 1u64 << (first.wrapping_add(j) & 63);
                    break;
                }
                at = at.wrapping_add(BONE_NAME_SIZE);
                j = j.wrapping_add(1);
            }
        }
        // The next token: past the comma, if that is what ended this one.
        let comma = c.lb(end) as u8 == b',';
        token = end.wrapping_add(comma as u32);
        if c.lb(token) as u8 == 0 {
            return Ok(mask);
        }
    }
}

/// `tCmpChanCache* gGenCacheBucket(int partID, int numChan)` (0x310f18,
/// `AnimDataBase_AllocChanCache`): build the channel cache of the animation part `part`: a ring
/// of 20 nodes (one 0x2d0-byte block "AnimChanCache" at `gChanCache[part]`), each node owning an
/// array of `numChan` 0x14-byte curve elements (`+4`), unused (`+0`) and linked to its
/// neighbours (`+0x1c` prev, `+0x20` next). The ring closes through the first node's `prev` and
/// the last node's `next`, and the head also goes to `gChanCacheLRU[part]`. Returns the block.
pub fn anim_data_base_alloc_chan_cache(c: &mut Cpu, part: u32, curves: u32) -> R<u32> {
    let pool_at = CHAN_CACHE.wrapping_add(part << 2);
    let block = call(
        c,
        OPERATOR_NEW,
        &[CHAN_CACHE_BLOCK, STR_ANIM_CHAN_CACHE, 0x2000_0000, 0],
    )?;
    wr32(c, pool_at, block);
    for n in 0..CHAN_CACHE_NODES {
        c.object::<ChanCacheNode>(block.wrapping_add(n * CN_SIZE));
    }
    let size = curves.wrapping_mul(CURVE_SIZE);
    for n in 0..CHAN_CACHE_NODES {
        let node = block.wrapping_add(n * CN_SIZE);
        with_chan_node(c, node, |x| {
            x.next = node.wrapping_add(CN_SIZE);
            x.prev = node.wrapping_sub(CN_SIZE);
            x.anim_chunk = 0;
        });
        let array = call(
            c,
            OPERATOR_NEW,
            &[size, STR_ANIM_CHAN_CACHE, 0x2000_0000, 0],
        )?;
        wr32(c, node + CN_ACCESS, array);
    }
    let last = block.wrapping_add((CHAN_CACHE_NODES - 1) * CN_SIZE);
    with_chan_node(c, block, |x| x.prev = last);
    with_chan_node(c, last, |x| x.next = block);
    wr32(c, CHAN_CACHE_LRU.wrapping_add(part << 2), block);
    Ok(block)
}

/// `void cAnimDataBase::purgeChanCache()` (0x311110, `AnimDataBase_FreeChanCaches`): release
/// the 48 channel caches. Of each existing cache every node's owner chunk loses its cache slot
/// (`cacheSlot = 0xff`) and the node's array is freed, then the block itself is freed and the
/// cache and its LRU head cleared. `flags` (the destructor's) rides along to `EA_MemFree`.
pub fn anim_data_base_free_chan_caches(c: &mut Cpu, _this: u32, flags: u32) -> R<()> {
    for i in 0..CHAN_CACHE_WORDS {
        let at = CHAN_CACHE + 4 * i;
        if rd32(c, at) == 0 {
            continue;
        }
        for n in 0..CHAN_CACHE_NODES {
            let node = rd32(c, at).wrapping_add(n * CN_SIZE);
            let owner = read_chan_node(c, node, |x| x.anim_chunk);
            if owner != 0 {
                c.sb(owner.wrapping_add(AC_CACHE_SLOT), 0xff);
            }
            let node = rd32(c, at).wrapping_add(n * CN_SIZE);
            let array = rd32(c, node + CN_ACCESS);
            if array != 0 {
                call(c, EA_MEM_FREE, &[array, flags])?;
            }
        }
        let block = rd32(c, at);
        if block != 0 {
            call(c, EA_MEM_FREE, &[block, flags])?;
        }
        wr32(c, at, 0);
        wr32(c, CHAN_CACHE_LRU + 4 * i, 0);
    }
    Ok(())
}

/// `cAdfDataSource::cAdfDataSource(tAdfArchive* data)` (0x311220, `cAdfDataSource_ctor`): no
/// loaded data, then the sections of `data`; returns `this`.
pub fn oc436_cadf_data_source_ctor(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    c.object::<AdfDataSource>(this);
    with_source(c, this, |s| s.data = 0);
    call(c, ADF_SET_DATA, &[this, data])?;
    Ok(this)
}

/// `cAdfDataSource::cAdfDataSource(const char* name)` (0x311250, `AdfDataSource_ctor`): load the
/// pack `name`, keep it as the data and populate from it; returns `this`.
pub fn adf_data_source_ctor_3(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    c.object::<AdfDataSource>(this);
    let pack = call(c, LOAD_PACK, &[name, 0])?;
    with_source(c, this, |s| s.data = pack);
    call(c, ADF_SET_DATA, &[this, pack])?;
    Ok(this)
}

/// `Vec4 cAnimModel::transformHotSpot(int id, int index)` (0x310458,
/// `RiderModel_GetPartPointWorld`, `out` in a0): hot spot `index` of the part whose id is `id`
/// as a world point: its local point (`w` = 1) through the part's scaled bone matrix
/// (`SkelMatricesScaled[bone + firstBone]`) on VU0. Written to `out` and returned; the root
/// origin when no part has the id.
pub fn rider_model_get_part_point_world(
    c: &mut Cpu,
    out: u32,
    this: u32,
    id: u32,
    index: u32,
) -> u32 {
    const ENTRY: u32 = 0x0031_0458;
    let (count, parts) = read_model(c, this, |m| (m.num_parts, m.parts));
    for i in 0..count.max(0) as u32 {
        let Some((pid, spots, first)) = read_part(c, ENTRY, parts, i, |p| {
            (p.id as u32, p.hot_spots, p.first_bone as u32)
        }) else {
            return out;
        };
        if pid == id {
            let spot = spots.wrapping_add(index << 4);
            let bone = rd32(c, spot + HOT_SPOT_BONE);
            let p = [
                VuF32(rd32(c, spot)),
                VuF32(rd32(c, spot + 4)),
                VuF32(rd32(c, spot + 8)),
                VuF32::ONE,
            ];
            let Some(w) = skel_matrix(c, this, MODEL_SKEL_SCALED, bone.wrapping_add(first)) else {
                (c.hooks.fatal)(
                    c,
                    ENTRY,
                    "RiderModel_GetPartPointWorld: matrix array missing or bone past its block",
                );
                return out;
            };
            let m: [[VuF32; 4]; 4] =
                std::array::from_fn(|r| std::array::from_fn(|l| VuF32(w[4 * r + l])));
            let mut r = [VuF32::ZERO; 4];
            for (l, lane) in r.iter_mut().enumerate() {
                let mut acc = m[0][l] * p[0];
                acc = VuF32::madd(acc, m[1][l], p[1]);
                acc = VuF32::madd(acc, m[2][l], p[2]);
                *lane = VuF32::madd(acc, m[3][l], p[3]);
            }
            wr_lanes(c, out, r);
            return out;
        }
    }
    for k in 0..4 {
        let w = rd32(c, ROOT_ORIGIN + 4 * k);
        wr32(c, out + 4 * k, w);
    }
    out
}

fn a_add_model_ref(c: &mut Cpu) {
    adapt(c, e_add_model_ref)
}

fn e_add_model_ref(c: &mut Cpu, a: &Args) -> Done {
    rider_model_add_model_ref(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_load_variant(c: &mut Cpu) {
    adapt(c, e_load_variant)
}

fn e_load_variant(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_load_variant(c, a.w(0), a.w(1), a.w(2), a.w(3))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_find_bone(c: &mut Cpu) {
    adapt(c, e_find_bone)
}

fn e_find_bone(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_model_find_bone(c, a.w(0), a.w(1), a.w(2))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_get_bone_mask(c: &mut Cpu) {
    adapt(c, e_get_bone_mask)
}

fn e_get_bone_mask(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(rider_model_get_bone_mask(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_alloc_chan_cache(c: &mut Cpu) {
    adapt(c, e_alloc_chan_cache)
}

fn e_alloc_chan_cache(c: &mut Cpu, a: &Args) -> Done {
    Ok(anim_data_base_alloc_chan_cache(c, a.w(0), a.w(1))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_free_chan_caches(c: &mut Cpu) {
    adapt(c, e_free_chan_caches)
}

fn e_free_chan_caches(c: &mut Cpu, a: &Args) -> Done {
    Ok(anim_data_base_free_chan_caches(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_cadf_ctor(c: &mut Cpu) {
    adapt(c, e_cadf_ctor)
}

fn e_cadf_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(oc436_cadf_data_source_ctor(c, a.w(0), a.w(1))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_adf_ctor(c: &mut Cpu) {
    adapt(c, e_adf_ctor)
}

fn e_adf_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(adf_data_source_ctor_3(c, a.w(0), a.w(1))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_get_part_point_world(c: &mut Cpu) {
    adapt(c, e_get_part_point_world)
}

fn e_get_part_point_world(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_model_get_part_point_world(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderModel_ShowPart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_part(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030e9e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_part)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        rider_model_show_part(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_HidePart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_hide_part(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030ea80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_hide_part)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        rider_model_hide_part(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_SamplePartTransform called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sample_part_transform(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030ecd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sample_part_transform)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_model_sample_part_transform(c, x0, x1, x2, x3);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_Render called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_render(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00310640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_render)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_model_render(c, x0, x1, x2, x3);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_FindBone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bone(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00310c48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bone)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_model_find_bone(c, x0, x1, x2);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimDataBase_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311048;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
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
        let ra = c.g[RA][0];
        let r = anim_data_base_ctor(c, x0);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_LoadVariant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_variant(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030d8b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_variant)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_model_load_variant(c, x0, x1, x2, x3);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_AddModelRef called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_model_ref(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030db70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_model_ref)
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
        rider_model_add_model_ref(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_IsPartVisible called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_part_visible(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030ebc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_part_visible)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = rider_model_is_part_visible(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_LockPart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lock_part(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030eca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lock_part)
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
        rider_model_lock_part(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimDataBase_FreeChanCaches called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_chan_caches(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311110;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_chan_caches)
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
        let ra = c.g[RA][0];
        let r = anim_data_base_free_chan_caches(c, x0, x1);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cAdfDataSource_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cadf_ctor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cadf_ctor)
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
        let ra = c.g[RA][0];
        let r = oc436_cadf_data_source_ctor(c, x0, x1);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AdfDataSource_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adf_ctor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_adf_ctor)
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
        let ra = c.g[RA][0];
        let r = adf_data_source_ctor_3(c, x0, x1);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AdfDataSource_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adf_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003112c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_adf_dtor)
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
        let ra = c.g[RA][0];
        let r = adf_data_source_dtor(c, x0, x1);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_SetColorScale called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_color_scale(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030dba0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_color_scale)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (a, b) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        rider_model_set_color_scale(c, x0, a, b);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_RenderShadow called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_render_shadow(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00310948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_render_shadow)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_model_render_shadow(c, x0, x1, x2, x3);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimDataBase_SampleChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sample_channel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sample_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = anim_data_base_sample_channel(c, x0, x1, x2, x3, x4, x5);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_db90, a_compare_int, "RiderModel_CompareInt"),
    (0x0030_dba0, a_set_color_scale, "RiderModel_SetColorScale"),
    (0x0030_e9e0, a_show_part, "RiderModel_ShowPart"),
    (0x0030_ea80, a_hide_part, "RiderModel_HidePart"),
    (0x0030_eb60, a_hide_all_parts, "RiderModel_HideAllParts"),
    (0x0030_ebc0, a_is_part_visible, "RiderModel_IsPartVisible"),
    (
        0x0030_ec18,
        a_show_part_variant,
        "RiderModel_ShowPartVariant",
    ),
    (0x0030_eca0, a_lock_part, "RiderModel_LockPart"),
    (
        0x0030_ecd8,
        a_sample_part_transform,
        "RiderModel_SamplePartTransform",
    ),
    (0x0031_0640, a_render, "RiderModel_Render"),
    (0x0031_0948, a_render_shadow, "RiderModel_RenderShadow"),
    (0x0031_0ea8, a_save_state, "RiderModel_SaveState"),
    (0x0031_0ee0, a_load_state, "RiderModel_LoadState"),
    (0x0031_1048, a_ctor, "AnimDataBase_ctor"),
    (0x0031_1088, a_dtor, "AnimDataBase_dtor"),
    (
        0x0031_10d0,
        a_reset_chan_cache_table,
        "AnimDataBase_ResetChanCacheTable",
    ),
    (0x0031_1290, a_adf_set_data, "AdfDataSource_SetData"),
    (0x0031_12c8, a_adf_dtor, "AdfDataSource_dtor"),
    (0x0031_1318, a_sample_channel, "AnimDataBase_SampleChannel"),
    (0x0030_d8b8, a_load_variant, "RiderModel_LoadVariant"),
    (0x0030_db70, a_add_model_ref, "RiderModel_AddModelRef"),
    (
        0x0031_0458,
        a_get_part_point_world,
        "RiderModel_GetPartPointWorld",
    ),
    (0x0031_0c48, a_find_bone, "RiderModel_FindBone"),
    (0x0031_0ce8, a_get_bone_mask, "RiderModel_GetBoneMask"),
    (
        0x0031_0f18,
        a_alloc_chan_cache,
        "AnimDataBase_AllocChanCache",
    ),
    (
        0x0031_1110,
        a_free_chan_caches,
        "AnimDataBase_FreeChanCaches",
    ),
    (0x0031_1220, a_cadf_ctor, "cAdfDataSource_ctor"),
    (0x0031_1250, a_adf_ctor, "AdfDataSource_ctor"),
];

#[cfg(test)]
mod record_tests {
    use super::{BonePose, expose_record, record};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn records_read_one_record_and_expose_one() {
        let mut c = Cpu::detached();
        let block = 0x10_0000;
        assert_eq!(record::<4>(&mut c, block, 0), None, "no live block");
        // Two whole records and a 4-byte tail.
        c.note_block(block, 0x24);
        for i in 0..9 {
            c.bus.write32(block + 4 * i, i);
        }
        assert_eq!(record::<4>(&mut c, block, 1), Some([4, 5, 6, 7]));
        assert_eq!(record::<4>(&mut c, block, 2), None, "the tail is no record");
        c.array::<BonePose>(block).unwrap().set(1, [40, 50, 60, 70]);
        c.array::<BonePose>(block).unwrap().set(0, [9; 4]);
        assert_eq!(record::<4>(&mut c, block, 1), Some([40, 50, 60, 70]));
        expose_record::<4>(&mut c, block, 1);
        assert_eq!(c.bus.read32(block + 0x10), 40, "the exposed record");
        assert_eq!(c.bus.read32(block), 0, "the others stay stale");
        assert!(c.live_array::<BonePose>(block).is_some(), "still typed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 300;
    // The data source and cache node offsets the fixtures write raw.
    const ADF_ANIMS: u32 = 0x8;
    const ADF_CHUNKS: u32 = 0xc;
    const ADF_CHANNEL_DATA: u32 = 0x14;
    const CN_PREV: u32 = 0x1c;
    const CN_NEXT: u32 = 0x20;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5d00_0002;
    /// The `SampleChannel` fake's call counter.
    const SC_N: u32 = DATA + 0x5004;

    // The model, its parts, the part index table, the LOD references and the matrix tables.
    const MODEL: u32 = DATA + 0x100;
    const PARTS: u32 = DATA + 0x400;
    const PIDX: u32 = DATA + 0x700;
    const REFS: u32 = DATA + 0x800;
    const MATS_A: u32 = DATA + 0x1000;
    const MATS_B: u32 = DATA + 0x1100;
    const MATS_C: u32 = DATA + 0x1200;
    /// The skeleton block of the replay-state tests.
    const SKEL_BLOCK: u32 = DATA + 0x1400;
    const CTX: u32 = DATA + 0x4000;
    const VTAB: u32 = DATA + 0x4100;

    // The model, part and LOD reference offsets the fixtures write raw.
    const AM_NUM_PARTS: u32 = 0x8;
    const AM_PARTS: u32 = 0xc;
    const AM_NUM_BONES: u32 = 0x10;
    const AM_MAX_PART_INDEX: u32 = 0x14;
    const AM_ALLOW_VARIANCE: u32 = 0x18;
    const AM_PART_INDEX: u32 = 0x1c;
    const AM_CURVE_BASE: u32 = 0x20;
    const AM_BONES: u32 = 0x2c;
    const AM_SKEL: u32 = 0x30;
    const AM_SKEL_SCALED: u32 = 0x34;
    const AM_INV_DEFAULT: u32 = 0x38;
    const AM_SCALE_Y: u32 = 0x144;
    const AM_MASK: u32 = 0x150;
    const AM_NUM_LOD_REFS: u32 = 0x4;
    const AM_NUM_TEXTURE_FILES: u32 = 0x60;
    const P_SIZE: u32 = 0x58;
    const P_ID: u32 = 0x0;
    const P_FIRST_BONE: u32 = 0x4;
    const P_MASK: u32 = 0x10;
    const P_LODS: u32 = 0x18;
    const P_BONE_NAMES: u32 = 0x38;
    const P_REF_INDEX: u32 = 0x50;
    const P_MORPH: u32 = 0xc;
    const P_HOT_SPOTS: u32 = 0x3c;
    const P_NUM_BONES: u32 = 0x44;
    const LR_PART: u32 = 0x0;
    const LR_DATA: u32 = 0x4;
    const LR_ENTRIES: u32 = 0x8;
    const LR_TABLE: u32 = 0xc;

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

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0,
        ];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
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

    macro_rules! gated {
        ($name:ident, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    /// The values the `SampleChannel` fake writes: ordinary, negative, out of the unit range.
    const SAMPLES: [f32; 16] = [
        0.0, 0.25, -0.25, 0.5, -0.5, 0.9, -0.9, 1.0, -1.0, 1.5, -1.5, 2.5, 0.1, -0.7, 3.3, 0.333,
    ];

    // `SampleChannel(db, out, st, channel, first, 3)`: three floats at `out`, picked by the call
    // index and `first` (so a wrong first curve shows in RAM).
    gated!(
        fake_sample_channel,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let n = c.bus.read32(SC_N);
            c.bus.write32(SC_N, n + 1);
            let out = c.g[A1][0] as u32;
            let first = c.g[T0][0] as u32;
            for i in 0..3u32 {
                let k = n.wrapping_mul(3).wrapping_add(i).wrapping_add(first) % 16;
                c.bus.write32(out + 4 * i, SAMPLES[k as usize].to_bits());
            }
            answer(c, 0);
        }
    );

    // `AllocChanCache(bank, curves)`: a node of the bank's pool, picked by the curve count.
    gated!(
        fake_alloc,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let bank = c.g[A0][0] as u32;
            let curves = c.g[A1][0] as u32;
            let pool = c.bus.read32(CHAN_CACHE + 4 * bank);
            answer(c, pool + CN_SIZE * (curves & 3));
        }
    );

    gated!(
        fake_decode,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );
    gated!(
        fake_eval,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );
    gated!(
        fake_free_caches,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );
    gated!(
        fake_ea_free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );
    gated!(
        fake_delete,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 7] = [
            (0x0031_1318, fake_sample_channel),
            (0x0031_0f18, fake_alloc),
            (0x0031_30a8, fake_decode),
            (0x0031_2c20, fake_eval),
            (0x0031_1110, fake_free_caches),
            (0x0031_7e98, fake_ea_free),
            (0x0031_7e50, fake_delete),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SC_N, 0);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    /// A model with six parts of random masks and LOD flags, a part table of eight entries
    /// (indexes into the parts, unloaded ones, a part past the maximum), and the random rest.
    /// `table_ok`: the part table is never missing.
    fn model_fix(c: &mut Cpu, r: &mut Rng, table_ok: bool) {
        fill(c, r, MODEL, 0x58);
        // The part array and the part table are typed arrays: each its own block.
        c.note_block(PARTS, 6 * P_SIZE);
        c.note_block(PIDX, 10 * 4);
        put32(c, MODEL + AM_NUM_PARTS, pick(r, &[0, 1, 3, 6, 0xffff_ffff]));
        put32(c, MODEL + AM_PARTS, PARTS);
        put32(
            c,
            MODEL + AM_MAX_PART_INDEX,
            pick(r, &[0xffff_ffff, 0, 3, 7]),
        );
        let table = if !table_ok && r.next_u32() % 6 == 0 {
            0
        } else {
            PIDX
        };
        put32(c, MODEL + AM_PART_INDEX, table);
        for i in 0..10 {
            let v = if table_ok {
                pick(r, &[0, 1, 2, 3, 4, 5])
            } else {
                pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5, 0xffff_ffff])
            };
            put32(c, PIDX + 4 * i, v);
        }
        for p in 0..6 {
            let e = PARTS + p * P_SIZE;
            fill(c, r, e, 22);
            for k in 0..4 {
                put32(c, e + P_LODS + 8 * k, pick(r, &[0, 1, 0, 1, 2]));
            }
        }
    }

    /// A part's mask has to be able to overlap the model's: a few bits from a small set.
    fn small_masks(c: &mut Cpu, r: &mut Rng) {
        for p in 0..6 {
            let e = PARTS + p * P_SIZE;
            put32(c, e + P_MASK, pick(r, &[0, 1, 2, 3, 0x10, 0x8000_0000]));
            put32(c, e + P_MASK + 4, pick(r, &[0, 1, 0x100]));
        }
        put32(c, MODEL + AM_MASK, pick(r, &[0, 1, 3, 0x10, 0xffff_ffff]));
        put32(c, MODEL + AM_MASK + 4, pick(r, &[0, 1, 0x100]));
    }

    fn visibility(typed: fn(&mut Cpu), entry: u32, table_ok: bool, channels: &'static [u32]) {
        run(typed, entry, &move |c, r, _| {
            model_fix(c, r, table_ok);
            small_masks(c, r);
            let part = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
            let channel = pick(r, channels);
            args(c, &[MODEL, part, channel]);
        });
    }

    // --- Part visibility. ----------------------------------------------------------------------

    /// Differing, equal and wrapping words.
    #[test]
    fn compare_int_boundary() {
        store_v0!(t, a_compare_int);
        run(t, 0x0030_db90, &|c, r, _| {
            for i in 0..4 {
                let any = r.next_u32();
                let v = pick(r, &[0, 1, 0x8000_0000, 0x7fff_ffff, 0xffff_ffff, any]);
                put32(c, DATA + 0x100 + 4 * i, v);
            }
            let (a, b) = (r.next_u32() % 4, r.next_u32() % 4);
            args(c, &[DATA + 0x100 + 4 * a, DATA + 0x100 + 4 * b]);
        });
    }

    /// Random float pairs (zeros, negatives, arbitrary bits).
    #[test]
    fn set_color_scale_boundary() {
        run(a_set_color_scale, 0x0030_dba0, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            c.f[12] = rf(r);
            c.f[13] = rf(r);
            args(c, &[MODEL]);
        });
    }

    /// A part past the maximum, a missing table, an unloaded part, a hit with a negative channel
    /// (all four slots) and with each slot.
    #[test]
    fn show_part_boundary() {
        visibility(a_show_part, 0x0030_e9e0, false, &[0xffff_ffff, 0, 1, 2, 3]);
    }

    /// As `show_part`; a single slot leaves the mask set when another slot is still used and
    /// takes it out when none is (the slots start random).
    #[test]
    fn hide_part_boundary() {
        visibility(a_hide_part, 0x0030_ea80, false, &[0xffff_ffff, 0, 1, 2, 3]);
    }

    /// No, one, several and a negative count of parts.
    #[test]
    fn hide_all_parts_boundary() {
        run(a_hide_all_parts, 0x0030_eb60, &|c, r, _| {
            model_fix(c, r, true);
            args(c, &[MODEL]);
        });
    }

    /// As `show_part`: the used flag of each slot, 0 for a missing part.
    #[test]
    fn is_part_visible_boundary() {
        store_v0!(t, a_is_part_visible);
        run(t, 0x0030_ebc0, &|c, r, _| {
            model_fix(c, r, false);
            let part = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
            let channel = pick(r, &[0, 1, 2, 3]);
            args(c, &[MODEL, part, channel]);
        });
    }

    /// As `show_part`; the variant lands in the part's reference index.
    #[test]
    fn show_part_variant_boundary() {
        run(a_show_part_variant, 0x0030_ec18, &|c, r, _| {
            model_fix(c, r, false);
            small_masks(c, r);
            let part = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
            args(c, &[MODEL, part, r.next_u32() % 5]);
        });
    }

    /// Every part number (no range check; the table is always there).
    #[test]
    fn lock_part_boundary() {
        run(a_lock_part, 0x0030_eca0, &|c, r, _| {
            model_fix(c, r, true);
            small_masks(c, r);
            args(c, &[MODEL, r.next_u32() % 10]);
        });
    }

    // --- Replay state. ---------------------------------------------------------------------------

    /// The stream's vtable: the slot at `slot` holds a delta and a fake method; the stream
    /// object points at it.
    fn stream_fix(c: &mut Cpu, r: &mut Rng, slot: u32) -> u32 {
        const STREAM: u32 = DATA + 0x900;
        const STREAM_VT: u32 = DATA + 0x940;
        put32(c, STREAM, STREAM_VT);
        let delta = pick(r, &[0, 8, 0x10, 0xfff8]);
        c.bus.write16(STREAM_VT + slot, delta as u16);
        put32(c, STREAM_VT + slot + 4, FAKE + 0x10);
        STREAM
    }

    /// Small, zero and large bone counts; both a positive and a negative slot delta.
    #[test]
    fn load_state_boundary() {
        run(a_load_state, 0x0031_0ee0, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            put32(
                c,
                MODEL + AM_NUM_BONES,
                pick(r, &[0, 1, 5, 0x100, 0xffff_ffff]),
            );
            let stream = stream_fix(c, r, 0x10);
            // A live typed skeleton: the stream sees its bytes (released before the call).
            put32(c, MODEL + AM_BONES, SKEL_BLOCK);
            c.note_block(SKEL_BLOCK, 0x100);
            let _ = c.array::<SkelPoses>(SKEL_BLOCK);
            args(c, &[MODEL, stream]);
        });
    }

    /// As `load_state`, through the other slot.
    #[test]
    fn save_state_boundary() {
        run(a_save_state, 0x0031_0ea8, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            put32(
                c,
                MODEL + AM_NUM_BONES,
                pick(r, &[0, 1, 5, 0x100, 0xffff_ffff]),
            );
            let stream = stream_fix(c, r, 0x8);
            // A live typed skeleton: the stream sees its bytes (released before the call).
            put32(c, MODEL + AM_BONES, SKEL_BLOCK);
            c.note_block(SKEL_BLOCK, 0x100);
            let _ = c.array::<SkelPoses>(SKEL_BLOCK);
            args(c, &[MODEL, stream]);
        });
    }

    // --- Animation data base and ADF data source. ----------------------------------------------

    /// The data base object (0x3fc bytes, random), `gp + 0xd08` random, the cache tables random:
    /// `memset` and the reset run for real.
    #[test]
    fn ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0031_1048, &|c, r, _| {
            let this = DATA + 0x2000;
            fill(c, r, this, 0x100);
            fill(c, r, CHAN_CACHE, 96);
            put32(c, GAME_GP + ANIM_DBS_GP, r.next_u32());
            args(c, &[this]);
        });
    }

    /// `flags` with and without the delete bit.
    #[test]
    fn dtor_boundary() {
        run(a_dtor, 0x0031_1088, &|c, r, _| {
            arm(c);
            put32(c, GAME_GP + ANIM_DBS_GP, r.next_u32());
            args(c, &[DATA + 0x2000, r.next_u32() % 4]);
        });
    }

    /// Both tables start random.
    #[test]
    fn reset_chan_cache_table_boundary() {
        run(a_reset_chan_cache_table, 0x0031_10d0, &|c, r, _| {
            fill(c, r, CHAN_CACHE, 96);
        });
    }

    #[test]
    fn adf_set_data_boundary() {
        run(a_adf_set_data, 0x0031_1290, &|c, r, _| {
            let this = DATA + 0x300;
            let src = DATA + 0x400;
            fill(c, r, this, 8);
            put32(c, src + 4, r.next_u32() % 0x4000);
            put32(c, src + 8, r.next_u32() % 0x4000);
            put32(c, src + 0xc, r.next_u32() % 0x4000);
            args(c, &[this, src]);
        });
    }

    /// No data and data; with and without the delete bit.
    #[test]
    fn adf_dtor_boundary() {
        run(a_adf_dtor, 0x0031_12c8, &|c, r, _| {
            arm(c);
            let this = DATA + 0x300;
            fill(c, r, this, 8);
            put32(c, this, pick(r, &[0, DATA + 0x500]));
            args(c, &[this, r.next_u32() % 4]);
        });
    }

    const DB: u32 = DATA + 0x1000;
    const ANIM: u32 = DATA + 0x1040;
    const CLIPS: u32 = DATA + 0x1100;
    const DESCS: u32 = DATA + 0x1400;
    const CDATA: u32 = DATA + 0x2000;
    const POOLS: u32 = DATA + 0x3000;

    /// The data base (clips, chunk descriptors, channel data), the anim state, the cache pools
    /// with a ring of four nodes each and their heads.
    fn sample_channel_fix(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, DB + ADF_ANIMS, CLIPS);
        put32(c, DB + ADF_CHUNKS, DESCS);
        put32(c, DB + ADF_CHANNEL_DATA, CDATA);
        let clip = pick(r, &[0, 1, 2]);
        put32(c, ANIM, clip << 8 | (r.next_u32() & 3));
        let time = pick(
            r,
            &[
                0,
                0.01f32.to_bits(),
                0.2f32.to_bits(),
                0.5f32.to_bits(),
                0.6333f32.to_bits(),
                1.0f32.to_bits(),
                5.0f32.to_bits(),
            ],
        );
        put32(c, ANIM + ST_TIME, time);
        for i in 0..3 {
            let e = CLIPS + i * AH_SIZE;
            fill(c, r, e, 5);
            put32(c, e + AH_CHUNK_INDEX, pick(r, &[0, 1, 4]));
            c.bus
                .write16(e + AH_CHUNKS_PER_PART, pick(r, &[1, 2, 3]) as u16);
            c.bus.write16(e + AH_NUM_FRAMES, 20);
            c.bus
                .write16(e + AH_FRAMES_PER_CHUNK, pick(r, &[2, 4, 8]) as u16);
        }
        // With no head every chunk is uncached, so that a cached node is never searched in an
        // empty list.
        let empty = [r.next_u32() % 5 == 0, r.next_u32() % 5 == 0];
        for i in 0..64 {
            let e = DESCS + 8 * i;
            put32(c, e, r.next_u32() % 0x200);
            let bank = pick(r, &[0, 1]);
            c.bus.write8(e + AC_PART_ID, bank as u8);
            let slot = if empty[bank as usize] {
                0xff
            } else {
                pick(r, &[0xff, 0xff, 0, 1, 2, 3])
            };
            c.bus.write8(e + AC_CACHE_SLOT, slot as u8);
            c.bus
                .write16(e + AC_NUM_FRAMES, (r.next_u32() % 64 + 1) as u16);
        }
        fill(c, r, CDATA, 0x200);
        for bank in 0..2u32 {
            let pool = POOLS + bank * 0x100;
            put32(c, CHAN_CACHE + 4 * bank, pool);
            for n in 0..4u32 {
                let node = pool + n * CN_SIZE;
                fill(c, r, node, 9);
                put32(c, node + CN_PREV, pool + (n + 3) % 4 * CN_SIZE);
                put32(c, node + CN_NEXT, pool + (n + 1) % 4 * CN_SIZE);
                let owner = DESCS + 8 * (r.next_u32() % 8);
                put32(c, node, pick(r, &[0, owner]));
            }
            let head = if empty[bank as usize] {
                0
            } else {
                pool + (r.next_u32() % 4) * CN_SIZE
            };
            put32(c, CHAN_CACHE_LRU + 4 * bank, head);
        }
        let channel = pick(r, &[0, 1]);
        let first = pick(r, &[0, 3, 6]);
        let max = pick(r, &[1, 3, 6]);
        args(c, &[DB, DATA + 0x1800, ANIM, channel, first, max]);
    }

    /// Frames before and past the end of the clip; cached chunks (the node at the head, the node
    /// just before it, a node elsewhere in the ring), uncached chunks with an empty list (the
    /// allocator), with a free node and with an owned node (evicted); chunks with fewer curves
    /// than asked for.
    #[test]
    fn sample_channel_boundary() {
        run(a_sample_channel, 0x0031_1318, &|c, r, _| {
            sample_channel_fix(c, r)
        });
    }

    // --- The part sampler. ---------------------------------------------------------------------

    const SDBS: u32 = DATA + 0x3000;
    const SDB: u32 = DATA + 0x3100;
    const SANIMS: u32 = DATA + 0x3300;
    const SCHUNKS: u32 = DATA + 0x3400;
    const ST: u32 = DATA + 0x3200;
    const SPARTS: u32 = DATA + 0x3600;
    const SPIDX: u32 = DATA + 0x3780;
    const SCURVES: u32 = DATA + 0x3800;
    const SINFO: u32 = DATA + 0x3900;
    const OUT: u32 = DATA + 0x3f00;

    fn sample_part_fix(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, GAME_GP + ANIM_DBS_GP, SDBS);
        for i in 0..4 {
            put32(c, SDBS + 4 * i, SDB);
        }
        put32(c, SDB + ADF_ANIMS, SANIMS);
        put32(c, SDB + ADF_CHUNKS, SCHUNKS);
        for i in 0..2 {
            let e = SANIMS + i * AH_SIZE;
            fill(c, r, e, 5);
            put32(c, e + AH_CHUNK_INDEX, pick(r, &[0, 2]));
            c.bus
                .write16(e + AH_NUM_PARTS, pick(r, &[0, 1, 2, 3]) as u16);
            c.bus
                .write16(e + AH_CHUNKS_PER_PART, pick(r, &[1, 2]) as u16);
        }
        for i in 0..32 {
            let e = SCHUNKS + 8 * i;
            fill(c, r, e, 2);
            c.bus.write8(e + AC_PART_ID, pick(r, &[0, 1, 2, 3]) as u8);
        }
        // The state: bank 0, clip 0 or 1, the root position and rotation, the alt flag.
        fill(c, r, ST, 0x18);
        put32(c, ST, pick(r, &[0, 1]) << 8);
        for i in 0..4 {
            put32(c, ST + ST_ROOT_POS + 4 * i, rf(r));
            put32(c, ST + ST_ROOT_ROT + 4 * i, rf(r));
        }
        put32(c, ST + ST_ALT, pick(r, &[0, 1, 5]));
        // The model: parts with their curve slot and bone info, the part table, the curve bases.
        put32(c, MODEL + AM_PARTS, SPARTS);
        put32(c, MODEL + AM_PART_INDEX, SPIDX);
        c.note_block(SPARTS, 4 * P_SIZE);
        c.note_block(SPIDX, 4 * 4);
        put32(c, MODEL + AM_CURVE_BASE, SCURVES);
        c.note_block(SCURVES, 16 * 4);
        for p in 0..4 {
            let e = SPARTS + p * P_SIZE;
            fill(c, r, e, 22);
            put32(c, e + P_FIRST_BONE, r.next_u32() % 4);
            put32(c, e + P_BONE_NAMES, SINFO + p * 0x60);
            put32(c, SPIDX + 4 * p, pick(r, &[0, 1, 2, 3]));
            let info = SINFO + p * 0x60;
            fill(c, r, info, 0x18);
            c.bus
                .write16(info + BN_PARENT, pick(r, &[0xffff, 0, 5]) as u16);
            c.bus
                .write16(info + BN_ALT_SLOT, pick(r, &[0, 1, 2]) as u16);
            for k in 0..4 {
                c.bus.write8(info + BN_AXIS + k, (r.next_u32() % 8) as u8);
            }
            for k in 0..4 {
                let v = if k == 3 {
                    pick(r, &[0, 1.0f32.to_bits(), 0.5f32.to_bits()])
                } else {
                    rf(r)
                };
                put32(c, info + BN_SCALE + 4 * k, v);
            }
        }
        for i in 0..16 {
            put32(c, SCURVES + 4 * i, r.next_u32() % 64);
        }
        for i in 0..8 {
            put32(c, IDENTITY_XF + 4 * i, rf(r));
        }
        for i in 0..4 {
            put32(c, ROOT_ORIGIN + 4 * i, rf(r));
        }
        fill(c, r, OUT, 8);
        let part = pick(r, &[0, 1, 2, 3, 7]);
        args(c, &[OUT, MODEL, ST, part]);
    }

    /// The view round-trips the whole block, including a tail that is not a whole word.
    #[test]
    fn bone_channel_index_view_round_trips() {
        let mut c = Cpu::detached();
        let block = 0x10_0000u32;
        c.note_block(block, 0x1e);
        for i in 0..0x1eu32 {
            c.bus.write8(block + i, (i * 7 + 1) as u8);
        }
        let before: Vec<u8> = (0..0x1e).map(|i| c.bus.read8(block + i)).collect();
        {
            let a = c.array::<BoneChannelIndex>(block).expect("live block");
            assert_eq!(a.len(), 7);
            assert!(a.get(7).is_none());
            assert_eq!(a.get(1), Some(u32::from_le_bytes([29, 36, 43, 50])));
        }
        for i in 0..0x1eu32 {
            c.bus.write8(block + i, 0);
        }
        c.flush_objects();
        let after: Vec<u8> = (0..0x1e).map(|i| c.bus.read8(block + i)).collect();
        assert_eq!(before, after);
    }

    /// The bone matrix view round-trips the whole block, including a tail that is not a whole
    /// matrix, and a write through the skeleton accessors lands in the flushed block.
    #[test]
    fn skel_matrices_view_round_trips() {
        let mut c = Cpu::detached();
        let model = 0x10_0000u32;
        let block = 0x10_1000u32;
        c.note_block(block, 0x8b);
        c.bus.write32(model + MODEL_SKEL, block);
        for i in 0..0x8bu32 {
            c.bus.write8(block + i, (i * 5 + 3) as u8);
        }
        let mut before: Vec<u8> = (0..0x8b).map(|i| c.bus.read8(block + i)).collect();
        assert_eq!(c.array::<SkelMatrices>(block).map(|a| a.len()), Some(2));
        assert!(skel_matrix(&mut c, model, MODEL_SKEL, 2).is_none());
        let m: BoneMatrix = std::array::from_fn(|j| 0x3f80_0000 + j as u32);
        assert!(set_skel_matrix(&mut c, model, MODEL_SKEL, 1, m));
        assert_eq!(skel_matrix(&mut c, model, MODEL_SKEL, 1), Some(m));
        for (j, w) in m.iter().enumerate() {
            before[0x40 + 4 * j..0x44 + 4 * j].copy_from_slice(&w.to_le_bytes());
        }
        for i in 0..0x8bu32 {
            c.bus.write8(block + i, 0);
        }
        c.flush_objects();
        let after: Vec<u8> = (0..0x8b).map(|i| c.bus.read8(block + i)).collect();
        assert_eq!(before, after);
    }

    /// The pose view round-trips the whole block, including a tail that is not a whole entry.
    #[test]
    fn bone_pose_view_round_trips() {
        let mut c = Cpu::detached();
        let block = 0x10_0000u32;
        c.note_block(block, 0x2b);
        for i in 0..0x2bu32 {
            c.bus.write8(block + i, (i * 7 + 1) as u8);
        }
        let before: Vec<u8> = (0..0x2b).map(|i| c.bus.read8(block + i)).collect();
        {
            let a = c.array::<BonePose>(block).expect("live block");
            assert_eq!(a.len(), 2);
            assert!(a.get(2).is_none());
            assert_eq!(
                a.get(1),
                Some(&[
                    u32::from_le_bytes([113, 120, 127, 134]),
                    u32::from_le_bytes([141, 148, 155, 162]),
                    u32::from_le_bytes([169, 176, 183, 190]),
                    u32::from_le_bytes([197, 204, 211, 218]),
                ])
            );
        }
        for i in 0..0x2bu32 {
            c.bus.write8(block + i, 0);
        }
        c.flush_objects();
        let after: Vec<u8> = (0..0x2b).map(|i| c.bus.read8(block + i)).collect();
        assert_eq!(before, after);
    }

    /// No channel for the part (the identity), a channel found first and later; a root and a
    /// non-root bone; the alt flag off and on (scale, axis remap, a direction and a point
    /// position); all eight axis selectors; quaternion components below and above one.
    #[test]
    fn sample_part_transform_boundary() {
        store_v0!(t, a_sample_part_transform);
        run(t, 0x0030_ecd8, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            sample_part_fix(c, r);
        });
    }

    // --- The renderers. ------------------------------------------------------------------------

    /// A model with `NUM_BONES` bones and four parts, each with four LODs of references (parts
    /// with a null part pointer included), the render context with its vtable (`draw` is the
    /// pass's draw slot), and the first-use flag random.
    fn render_fix(c: &mut Cpu, r: &mut Rng, draw: u32, once: u32) {
        fill(c, r, MODEL, 0x58);
        put32(c, MODEL + AM_NUM_BONES, pick(r, &[0, 1, 3, 0xffff_ffff]));
        put32(c, MODEL + AM_NUM_PARTS, pick(r, &[0, 1, 3, 4, 0xffff_ffff]));
        put32(c, MODEL + AM_PARTS, PARTS);
        c.note_block(PARTS, 4 * P_SIZE);
        put32(c, MODEL + AM_ALLOW_VARIANCE, pick(r, &[0, 1]));
        put32(c, MODEL + AM_SKEL, MATS_A);
        put32(c, MODEL + AM_SKEL_SCALED, MATS_B);
        put32(c, MODEL + AM_INV_DEFAULT, MATS_C);
        // The two bone matrix arrays are typed arrays: three matrices each, each its own block.
        c.note_block(MATS_A, 0xc0);
        c.note_block(MATS_B, 0xc0);
        for i in 0..0x30 {
            put32(c, MATS_A + 4 * i, rf(r));
            put32(c, MATS_B + 4 * i, rf(r));
            put32(c, MATS_C + 4 * i, rf(r));
        }
        put32(c, MODEL + AM_SCALE_Y, rf(r));
        for p in 0..4 {
            let e = PARTS + p * P_SIZE;
            fill(c, r, e, 22);
            put32(c, e + P_ID, pick(r, &[0, 1, 2, 3]));
            put32(c, e + P_REF_INDEX, pick(r, &[0, 1, 2, 3]));
            for k in 0..4 {
                let refs = REFS + (p * 4 + k) * 0x40;
                c.note_block(refs, 4 * 0x10);
                put32(c, e + P_LODS + 8 * k, pick(r, &[0, 1, 1]));
                put32(c, e + P_LODS + 8 * k + 4, refs);
                for q in 0..4 {
                    let lr = refs + q * 0x10;
                    put32(c, lr + LR_PART, pick(r, &[0, DATA + 0x8000, DATA + 0x8100]));
                    put32(c, lr + LR_DATA, r.next_u32());
                    put32(c, lr + LR_ENTRIES, r.next_u32() % 8);
                    put32(c, lr + LR_TABLE, r.next_u32());
                }
            }
        }
        put32(c, GAME_GP + CTX_PTR, CTX);
        put32(c, CTX + CTX_VTABLE, VTAB);
        for (i, slot) in [VT_MATRICES, draw].into_iter().enumerate() {
            let delta = pick(r, &[0, 0x20, 0x40]);
            c.bus.write16(VTAB + slot, delta as u16);
            put32(c, VTAB + slot + 4, FAKE + 0x10 * i as u32);
        }
        put32(c, GAME_GP + once, pick(r, &[0, 1]));
        let lod = r.next_u32() % 4;
        args(c, &[MODEL, lod, r.next_u32(), r.next_u32()]);
    }

    /// Bones none, one and several (and a negative count); parts none, some and a negative
    /// count; per-part references and one matrix fill per LOD; unused LODs, null references,
    /// the board part id and the other ids; the first-use flag set and clear.
    #[test]
    fn render_boundary() {
        run(a_render, 0x0031_0640, &|c, r, _| {
            render_fix(c, r, VT_DRAW, 0x2858)
        });
    }

    /// As `render`, with the shadow pass's table, array and draw slot, and the ids 1 and 2.
    #[test]
    fn render_shadow_boundary() {
        run(a_render_shadow, 0x0031_0948, &|c, r, _| {
            render_fix(c, r, VT_DRAW_SHADOW, 0x285c)
        });
    }

    // --- List 2. -------------------------------------------------------------------------------

    macro_rules! store_v0_64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// The `operator new` fake's call counter.
    const NEW_N: u32 = DATA + 0x5008;
    /// The pack the `FILE_loadpack` fake hands out.
    const PACK: u32 = DATA + 0x2400;
    /// A part header, the chunk owners, the bone name records, the name strings, the hot spots
    /// and the scaled bone matrices.
    const HDR: u32 = DATA + 0x1800;
    const OWN: u32 = DATA + 0x1400;
    const NAMES: u32 = DATA + 0x7000;
    const TOK: u32 = DATA + 0x6800;
    const HS: u32 = DATA + 0x1400;
    const SK: u32 = DATA + 0x1000;

    // `operator new`: a block of the test heap by call index (nothing is written into it by the
    // fake; the typed side and the old body see the same pointers).
    gated!(
        fake_new,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let n = c.bus.read32(NEW_N);
            c.bus.write32(NEW_N, n + 1);
            // A tagged block, as the allocator notes it.
            let size = c.g[A0][0] as u32;
            c.note_block(DATA + 0xa000 + n * 0x400, size);
            answer(c, DATA + 0xa000 + n * 0x400)
        }
    );
    gated!(
        fake_mem_fill,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, 0) }
    );
    gated!(
        fake_load_pack,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| { answer(c, PACK) }
    );

    /// [`arm`] and the fakes of list 2.
    fn arm2(c: &mut Cpu) {
        arm(c);
        let slots: [(u32, fn(&mut Cpu)); 3] = [
            (0x0031_7e30, fake_new),
            (0x003e_6448, fake_mem_fill),
            (0x003e_22f0, fake_load_pack),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(NEW_N, 0);
    }

    fn put_str(c: &mut Cpu, a: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
        c.bus.write8(a + s.len() as u32, 0);
    }

    /// One word per call to `RiderModel_AddModelRef`: the count is 0, 1, several or large.
    #[test]
    fn add_model_ref_boundary() {
        run(a_add_model_ref, 0x0030_db70, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            put32(c, MODEL + AM_NUM_TEXTURE_FILES, pick(r, &[0, 1, 5, 40]));
            args(c, &[MODEL, r.next_u32()]);
        });
    }

    /// No, one and several parts; the id of the header (a signed byte, negative too) found in
    /// the model (an existing part: each LOD, each reference slot) or not (a new part: four
    /// allocations and fills, the fields from the header, the count).
    #[test]
    fn load_variant_boundary() {
        run(a_load_variant, 0x0030_d8b8, &|c, r, _| {
            arm2(c);
            fill(c, r, MODEL, 0x58);
            put32(c, MODEL + AM_NUM_PARTS, pick(r, &[0, 1, 3]));
            let lod_refs = pick(r, &[1, 2, 4]);
            put32(c, MODEL + AM_NUM_LOD_REFS, lod_refs);
            put32(c, MODEL + AM_PARTS, PARTS);
            // The part array (room for the new part) and each LOD's refs are typed arrays;
            // the `used` words are 0 or 1 whole (the typed flag keeps the bytes after it).
            c.note_block(PARTS, 4 * P_SIZE);
            for p in 0..4 {
                let e = PARTS + p * P_SIZE;
                if p < 3 {
                    fill(c, r, e, 22);
                    put32(c, e + P_ID, pick(r, &[0, 1, 2, 3, 0xffff_ffff]));
                }
                for k in 0..4 {
                    put32(c, e + P_LODS + 8 * k, pick(r, &[0, 1]));
                    if p < 3 {
                        let refs = REFS + (p * 4 + k) * 0x40;
                        put32(c, e + P_LODS + 8 * k + 4, refs);
                        c.note_block(refs, 4 * 0x10);
                    }
                }
            }
            fill(c, r, HDR, 0x18);
            c.bus.write8(HDR + 0x52, pick(r, &[0, 1, 2, 3, 0xff]) as u8);
            // A variant the model has (a new part's refs hold `numLodRefs` of them).
            let (lod, index) = (r.next_u32() % 4, r.next_u32() % lod_refs);
            args(c, &[MODEL, lod, HDR, index]);
        });
    }

    /// The model of the name lookups: three parts of bone name records ("a", "b", "c", "ab"), the
    /// part index table (`neg`: unmapped parts too), the maximum, the morph channel and the
    /// counts (0, 1, several and negative).
    fn bone_names_fix(c: &mut Cpu, r: &mut Rng, neg: bool) {
        const RECS: [&[u8]; 4] = [b"a", b"b", b"c", b"ab"];
        fill(c, r, MODEL, 0x58);
        put32(c, MODEL + AM_PARTS, PARTS);
        put32(c, MODEL + AM_PART_INDEX, PIDX);
        c.note_block(PARTS, 3 * P_SIZE);
        c.note_block(PIDX, 10 * 4);
        put32(
            c,
            MODEL + AM_MAX_PART_INDEX,
            pick(r, &[0xffff_ffff, 2, 9, 9, 9]),
        );
        put32(c, MODEL + AM_NUM_BONES, pick(r, &[0, 3, 40, 63]));
        for i in 0..10 {
            let v = if neg {
                pick(r, &[0xffff_ffff, 0, 1, 2, 0, 1, 2])
            } else {
                pick(r, &[0, 1, 2])
            };
            put32(c, PIDX + 4 * i, v);
        }
        for p in 0..3 {
            let e = PARTS + p * P_SIZE;
            fill(c, r, e, 22);
            put32(c, e + P_FIRST_BONE, r.next_u32() % 5);
            put32(c, e + P_MORPH, pick(r, &[0xffff_ffff, 0, 1, 5]));
            put32(c, e + P_BONE_NAMES, NAMES + p * 0x400);
            put32(c, e + P_NUM_BONES, pick(r, &[0, 1, 3, 5, 5, 0xffff_ffff]));
            for j in 0..5 {
                let rec = NAMES + p * 0x400 + j * BONE_NAME_SIZE;
                let s = RECS[(r.next_u32() % 4) as usize];
                put_str(c, rec, s);
            }
        }
        put_str(c, STR_MORPH, b"morph");
    }

    /// A name among the records of the parts (the first, a later one, none; "ab" is not "a"),
    /// parts through the table.
    #[test]
    fn find_bone_boundary() {
        store_v0!(t, a_find_bone);
        run(t, 0x0031_0c48, &|c, r, _| {
            bone_names_fix(c, r, false);
            let name: &[u8] =
                [b"a" as &[u8], b"b", b"c", b"ab", b"zz"][(r.next_u32() % 5) as usize];
            put_str(c, TOK, name);
            let part = r.next_u32() % 10;
            args(c, &[MODEL, part, TOK]);
        });
    }

    /// A part past the maximum, without a table entry (negative index); no names, one and
    /// several, with a trailing comma and an empty token between commas; names that are a
    /// prefix of "morph" (with and without a morph channel), bone names that match exactly and
    /// only by prefix, unknown names.
    #[test]
    fn get_bone_mask_boundary() {
        store_v0_64!(t, a_get_bone_mask);
        run(t, 0x0031_0ce8, &|c, r, _| {
            bone_names_fix(c, r, true);
            const TOKENS: [&str; 8] = ["a", "b", "c", "morph", "mor", "ab", "zz", ""];
            let count = r.next_u32() % 5;
            let mut s = String::new();
            for i in 0..count {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(TOKENS[(r.next_u32() % 8) as usize]);
            }
            if r.next_u32() % 4 == 0 {
                s.push(',');
            }
            put_str(c, TOK, s.as_bytes());
            let part = r.next_u32() % 10;
            args(c, &[MODEL, part, TOK]);
        });
    }

    /// The first and a later cache, the head table random before: the block and the 20 nodes
    /// (each with a curve array), the ring closed and the head set; no and many curves.
    #[test]
    fn alloc_chan_cache_boundary() {
        store_v0!(t, a_alloc_chan_cache);
        run(t, 0x0031_0f18, &|c, r, _| {
            arm2(c);
            fill(c, r, CHAN_CACHE, 96);
            let part = pick(r, &[0, 1, 5, 47]);
            args(c, &[part, pick(r, &[0, 1, 3, 100])]);
        });
    }

    /// A mix of empty and existing caches (some nodes without an owner or without a curve
    /// array); `flags` with and without the delete bit. (The table is never empty after the
    /// nodes: only a callee could clear it.)
    #[test]
    fn free_chan_caches_boundary() {
        run(a_free_chan_caches, 0x0031_1110, &|c, r, _| {
            arm(c);
            fill(c, r, OWN, 6);
            for i in 0..CHAN_CACHE_WORDS {
                let pool = DATA + 0x10000 + i * 0x300;
                let live = r.next_u32() % 3 != 0;
                put32(c, CHAN_CACHE + 4 * i, if live { pool } else { 0 });
                put32(c, CHAN_CACHE_LRU + 4 * i, r.next_u32());
                if live {
                    for n in 0..CHAN_CACHE_NODES {
                        let node = pool + n * CN_SIZE;
                        put32(c, node, pick(r, &[0, OWN, OWN + 8, OWN + 16]));
                        put32(
                            c,
                            node + CN_ACCESS,
                            pick(r, &[0, DATA + 0x500, DATA + 0x600]),
                        );
                    }
                }
            }
            args(c, &[DATA + 0x2000, r.next_u32() % 4]);
        });
    }

    fn adf_archive(c: &mut Cpu, r: &mut Rng, src: u32) {
        put32(c, src + 4, r.next_u32() % 0x4000);
        put32(c, src + 8, r.next_u32() % 0x4000);
        put32(c, src + 0xc, r.next_u32() % 0x4000);
    }

    /// The data cleared and the sections published (`SetData` runs for real).
    #[test]
    fn cadf_ctor_boundary() {
        store_v0!(t, a_cadf_ctor);
        run(t, 0x0031_1220, &|c, r, _| {
            let this = DATA + 0x300;
            let src = DATA + 0x400;
            fill(c, r, this, 8);
            adf_archive(c, r, src);
            args(c, &[this, src]);
        });
    }

    /// The pack from the loader, kept as the data and published (`SetData` runs for real).
    #[test]
    fn adf_ctor_boundary() {
        store_v0!(t, a_adf_ctor);
        run(t, 0x0031_1250, &|c, r, _| {
            arm2(c);
            let this = DATA + 0x300;
            fill(c, r, this, 8);
            adf_archive(c, r, PACK);
            args(c, &[this, r.next_u32()]);
        });
    }

    /// No, one and several parts (a negative count); the id found in the first or a later part,
    /// or in none (the origin); hot spots and bone indexes; random matrices.
    #[test]
    fn get_part_point_world_boundary() {
        store_v0!(t, a_get_part_point_world);
        run(t, 0x0031_0458, &|c, r, _| {
            fill(c, r, MODEL, 0x58);
            put32(c, MODEL + AM_NUM_PARTS, pick(r, &[0, 1, 3, 4, 0xffff_ffff]));
            put32(c, MODEL + AM_PARTS, PARTS);
            c.note_block(PARTS, 4 * P_SIZE);
            put32(c, MODEL + AM_SKEL_SCALED, SK);
            c.note_block(SK, 8 * 0x40);
            for p in 0..4 {
                let e = PARTS + p * P_SIZE;
                fill(c, r, e, 22);
                put32(c, e + P_ID, pick(r, &[0, 1, 2, 3]));
                put32(c, e + P_FIRST_BONE, r.next_u32() % 3);
                put32(c, e + P_HOT_SPOTS, HS + p * 0x40);
                for s in 0..4 {
                    let h = HS + p * 0x40 + s * 16;
                    for k in 0..3 {
                        let v = rf(r);
                        put32(c, h + 4 * k, v);
                    }
                    put32(c, h + HOT_SPOT_BONE, r.next_u32() % 3);
                }
            }
            for i in 0..8 * 16 {
                let v = rf(r);
                put32(c, SK + 4 * i, v);
            }
            for i in 0..4 {
                let v = rf(r);
                put32(c, ROOT_ORIGIN + 4 * i, v);
            }
            fill(c, r, OUT, 4);
            let id = pick(r, &[0, 1, 2, 3, 7]);
            args(c, &[OUT, MODEL, id, r.next_u32() % 4]);
        });
    }
}

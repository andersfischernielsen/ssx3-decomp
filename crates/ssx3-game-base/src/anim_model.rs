//! The animated model (`cAnimModel`, 0x160 bytes, called `RiderModel` in the old names) and the
//! arrays it owns (`docs/plans/typed-state.md`): its parts (tag "ModelRefs", one [`ModelPart`]
//! per part), the part-number index (tag "PartModelOffset", one word per part number) and each
//! part's LOD refs (tag "ModelVariant", one [`LodRef`] per variant of a LOD slot).
//!
//! The constructor adopts the model; every reader and writer goes through [`read_model`] and
//! [`with_model`], which act on the typed model when one lives at the pointer, else on the guest
//! bytes. The parts and LOD refs are [`Records`], the part index a [`PartIndex`] (`GuestArray`s):
//! their writers adopt them ([`with_record`], [`set_part_slot`]), their readers read the typed
//! array when there is one, else the one record ([`read_record`], [`part_slot`]). Raw code that
//! reads or writes an array through a pointer (`qsort` on the parts) runs after
//! `c.release_object(array)`.
//!
//! The per-bone arrays (`bones`, the bone matrices, the local pose, `boneChannelIndex`) are
//! their own typed arrays in `ssx3_game_animation::animmodel`; the morph channels stay a guest
//! buffer (the renderer reads them through the pointer).

use ssx3_ee_rt::{Bus, Cpu, GuestArray, GuestObject};

ssx3_ee_rt::guest_struct! {
    /// `cAnimModel`. Names from the reference C++ (`include/animation/animmodel.h`).
    pub struct AnimModel: 0x160 {
        0x000 =>
            /// The part capacity (`MaxModelParts`, `cAnimModel::init`'s count).
            pub max_parts: i32,
        0x004 =>
            /// The refs per LOD slot (`numLodRefs`, `init`'s variant count).
            pub num_lod_refs: i32,
        0x008 =>
            /// The parts in use (`numParts`).
            pub num_parts: i32,
        0x00c =>
            /// The parts (`sAnimModelPart*`, [`ModelParts`]).
            pub parts: u32,
        0x010 =>
            /// The bones and matrices (`numBones`); also the first morph channel bit.
            pub num_bones: i32,
        0x014 =>
            /// The highest part number (`maxPartIndex`).
            pub max_part_index: i32,
        0x018 =>
            /// Nonzero: draw each part's current variant (`AllowVariance`).
            pub allow_variance: i32,
        0x01c =>
            /// Part number to index into `parts`, below 0: none (`partIndex`, [`PartIndex`]).
            pub part_index: u32,
        0x020 =>
            /// Each bone's first channel (`boneChannelIndex`).
            pub bone_channel_index: u32,
        0x024 =>
            /// The local bone positions (`localPos`).
            pub local_pos: u32,
        0x028 =>
            /// The local bone rotations (`localRot`).
            pub local_rot: u32,
        0x02c =>
            /// The skeleton (`bones`, 32 bytes a bone).
            pub bones: u32,
        0x030 =>
            /// The bone matrices (`SkelMatrices`).
            pub skel_matrices: u32,
        0x034 =>
            /// The scaled bone matrices (`SkelMatricesScaled`).
            pub skel_matrices_scaled: u32,
        0x038 =>
            /// The inverse default matrices (`InvDefaultMatrices`).
            pub inv_default_matrices: u32,
        0x03c =>
            /// The morph channels (`float*`, a guest buffer).
            pub morph_channels: u32,
        0x040 =>
            /// The blended-matrix table of each LOD (`lodInfo[4]`: `NumEntries`, `Table`).
            pub lod_info: [[u32; 2]; 4],
        0x060 =>
            /// The texture files in use (`NumTextureFiles`).
            pub num_texture_files: i32,
        0x064 =>
            /// The texture files (`TextureFiles[50]`).
            pub texture_files: [u32; 50],
        0x12c =>
            /// The texture refs (`NumTextureRefs`).
            pub num_texture_refs: i32,
        0x130 =>
            /// `TextureRefs` (`tTextureRef*`).
            pub texture_refs: u32,
        0x134 =>
            /// Not named in the reference (`unk_134`).
            pub unk_134: [u32; 3],
        0x140 =>
            /// The scale (`ScaleVect`: length, width, width, 1).
            pub scale: [f32; 4],
        0x150 =>
            /// The enabled parts (`mask`, 64 bits).
            pub mask: u64,
        0x158 =>
            /// The animation's minimum parts (`AnimMinPartsMask`, 64 bits).
            pub anim_min_parts_mask: u64,
    }
}

impl AnimModel {
    /// `lodInfo[lod]`'s `NumEntries` and `Table`.
    pub fn lod_entries(&self, lod: usize) -> u32 {
        self.lod_info[lod][0]
    }

    pub fn lod_table(&self, lod: usize) -> u32 {
        self.lod_info[lod][1]
    }
}

/// Read the model at `addr`: the typed model when one lives there, else its guest bytes.
pub fn read_model<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&AnimModel) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the model at `addr`: the typed model when one lives there, else its guest bytes.
pub fn with_model<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut AnimModel) -> R) -> R {
    c.with_view(addr, f)
}

ssx3_ee_rt::guest_record! {
    /// One LOD slot of a part (`sAnimModelLod`, 8 bytes). The four slots double as the part's
    /// channels: enabling a part sets `used` on all four.
    pub struct LodSlot: 0x8 {
        0x0 =>
            /// Drawable at this LOD (`used`, a `bool` the code stores as a word).
            pub used: u32,
        0x4 =>
            /// The LOD's refs (`sAnimModelLodRef*`, `numLodRefs` [`LodRef`]s).
            pub refs: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// One model part (`sAnimModelPart`, 0x58 bytes; On Tour's `tModelPartRef`).
    pub struct ModelPart: 0x58 {
        0x00 =>
            /// The part id (the MDF part header's signed byte at +0x52).
            pub id: i32,
        0x04 =>
            /// The part's first bone.
            pub first_bone: i32,
        0x08 =>
            /// `PartMorphOffset`: the part's first morph channel.
            pub morph_offset: i32,
        0x0c =>
            /// `PartMorphIndex`: the part's first morph channel bit, below 0: none.
            pub morph_index: i32,
        0x10 =>
            /// The part's bones and channels (`mask`, 64 bits).
            pub mask: u64,
        0x18 =>
            /// The four LOD slots (`lods[4]`).
            pub lods: [LodSlot; 4],
        0x38 =>
            /// The bone names (`numBones` names of 0x50 bytes).
            pub bone_names: u32,
        0x3c =>
            /// `HotSpots` (in the part's data).
            pub hot_spots: u32,
        0x40 =>
            /// `MorphTargInfo` (in the part's data).
            pub morph_targ_info: u32,
        0x44 =>
            /// The part's bones (`numBones`).
            pub num_bones: i32,
        0x48 =>
            /// `NumHotSpots`.
            pub num_hot_spots: i32,
        0x4c =>
            /// `NumMorphTargs`.
            pub num_morph_targs: i32,
        0x50 =>
            /// The current variant (`refIndex`, an index into each slot's refs).
            pub ref_index: i32,
        0x54 =>
            /// Not named in the reference (`unk_54`).
            pub unk_54: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// One variant of a LOD slot (`sAnimModelLodRef`, 0x10 bytes; On Tour's `tModelPartVariant`).
    pub struct LodRef: 0x10 {
        0x0 =>
            /// The MDF part header (nonzero: drawable).
            pub part: u32,
        0x4 =>
            /// The part's data (`part + 0x60`).
            pub data: u32,
        0x8 =>
            /// The blended-matrix table's `NumEntries`.
            pub blend_entries: i32,
        0xc =>
            /// The blended-matrix table's `Table`.
            pub blend_table: u32,
    }
}

/// A guest struct that is an array element: its size in the array.
pub trait Record: GuestObject {
    const BYTES: u32;
}

impl Record for ModelPart {
    const BYTES: u32 = ModelPart::SIZE;
}

impl Record for LodRef {
    const BYTES: u32 = LodRef::SIZE;
}

/// An array of [`Record`]s, the whole allocation: whole records and, when the block is not a
/// whole number of records, the `tail` bytes, so every bit pattern round-trips.
pub struct Records<T> {
    entries: Vec<T>,
    tail: Vec<u8>,
}

impl<T> Records<T> {
    pub fn get(&self, i: u32) -> Option<&T> {
        self.entries.get(i as usize)
    }

    pub fn get_mut(&mut self, i: u32) -> Option<&mut T> {
        self.entries.get_mut(i as usize)
    }

    pub fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<T: Record> GuestArray for Records<T> {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / T::BYTES;
        Records {
            entries: (0..n)
                .map(|i| T::load(bus, addr.wrapping_add(T::BYTES * i)))
                .collect(),
            tail: bus.read_bytes(
                addr.wrapping_add(n * T::BYTES),
                (len - n * T::BYTES) as usize,
            ),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, e) in self.entries.iter().enumerate() {
            e.store(bus, addr.wrapping_add(T::BYTES * i as u32));
        }
        let at = addr.wrapping_add(T::BYTES * self.entries.len() as u32);
        bus.write_bytes(at, &self.tail);
    }
}

/// The model's parts (`cAnimModel::parts`, tag "ModelRefs").
pub type ModelParts = Records<ModelPart>;

/// A LOD slot's refs (`sAnimModelLod::refs`, tag "ModelVariant").
pub type LodRefs = Records<LodRef>;

/// Read record `i` of the [`Records`] array at `array` through `f`: the typed array's record when
/// one lives there, else that record read from the block. `None` when `array` is in no live block
/// or `i` is past its whole records (the caller halts).
pub fn read_record<T: Record, R>(
    c: &mut Cpu,
    array: u32,
    i: u32,
    f: impl FnOnce(&T) -> R,
) -> Option<R> {
    if let Some(t) = c.live_array::<Records<T>>(array) {
        return t.get(i).map(f);
    }
    if i >= c.block_len(array)? / T::BYTES {
        return None;
    }
    Some(f(&T::load(&mut c.bus, array.wrapping_add(T::BYTES * i))))
}

/// Change record `i` of the array at `array`, adopting the array; `None` when `array` is in no
/// live block or `i` is past its whole records (the caller halts).
pub fn with_record<T: Record, R>(
    c: &mut Cpu,
    array: u32,
    i: u32,
    f: impl FnOnce(&mut T) -> R,
) -> Option<R> {
    c.array::<Records<T>>(array)?.get_mut(i).map(f)
}

/// The part-number index (`cAnimModel::partIndex`, tag "PartModelOffset"): one word per part
/// number, the part's index into `parts` or below 0. The whole allocation: the words and, when
/// the block is not a whole number of words, the `tail` bytes.
pub struct PartIndex {
    words: Vec<i32>,
    tail: Vec<u8>,
}

impl PartIndex {
    pub fn get(&self, i: u32) -> Option<i32> {
        self.words.get(i as usize).copied()
    }

    pub fn set(&mut self, i: u32, v: i32) -> bool {
        match self.words.get_mut(i as usize) {
            Some(w) => {
                *w = v;
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> u32 {
        self.words.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl GuestArray for PartIndex {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / 4;
        PartIndex {
            words: (0..n)
                .map(|i| bus.read32(addr.wrapping_add(4 * i)) as i32)
                .collect(),
            tail: bus.read_bytes(addr.wrapping_add(4 * n), (len - 4 * n) as usize),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, &w) in self.words.iter().enumerate() {
            bus.write32(addr.wrapping_add(4 * i as u32), w as u32);
        }
        bus.write_bytes(addr.wrapping_add(4 * self.words.len() as u32), &self.tail);
    }
}

/// Word `i` of the part index at `array`: the typed index when one lives there, else the word
/// in the block. `None` when `array` is in no live block or `i` is past its words.
pub fn part_slot(c: &mut Cpu, array: u32, i: u32) -> Option<i32> {
    if let Some(t) = c.live_array::<PartIndex>(array) {
        return t.get(i);
    }
    if i >= c.block_len(array)? / 4 {
        return None;
    }
    Some(c.bus.read32(array.wrapping_add(4 * i)) as i32)
}

/// Set word `i` of the part index at `array`, adopting it; `false` when `array` is in no live
/// block or `i` is past its words.
pub fn set_part_slot(c: &mut Cpu, array: u32, i: u32, v: i32) -> bool {
    c.array::<PartIndex>(array)
        .map(|t| t.set(i, v))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        AnimModel::check_layout();
        ModelPart::check_layout();
        LodRef::check_layout();
        assert_eq!(<LodSlot as ssx3_ee_rt::guest_struct::GuestField>::SIZE, 8);
    }

    #[test]
    fn a_view_changes_the_live_model_or_else_the_bytes() {
        const LIVE: u32 = 0x0010_0000;
        const RAW: u32 = 0x0010_0200;
        let mut c = Cpu::detached();
        c.bus.write32(LIVE + 0x30, 0x11);
        c.object::<AnimModel>(LIVE);
        with_model(&mut c, LIVE, |m| m.mask = 0x1_0000_0002);
        with_model(&mut c, RAW, |m| m.scale[1] = f32::from_bits(0x3f80_0000));
        assert_eq!(
            read_model(&mut c, LIVE, |m| (m.skel_matrices, m.mask)),
            (0x11, 0x1_0000_0002)
        );
        assert_eq!(
            c.bus.read32(LIVE + 0x150),
            0,
            "the live model keeps the value"
        );
        assert_eq!(c.bus.read32(RAW + 0x144), 0x3f80_0000);
    }

    #[test]
    fn records_round_trip_and_read_typed_or_raw() {
        const PARTS: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        // Two parts and a 3-byte tail.
        let len = 2 * ModelPart::SIZE + 3;
        c.note_block(PARTS, len);
        for i in 0..len {
            c.bus.write8(PARTS + i, (i * 7) as u8);
        }
        let before = c.bus.read_bytes(PARTS, len as usize);
        let raw_id = read_record(&mut c, PARTS, 1, |p: &ModelPart| p.id).expect("part 1");
        assert!(read_record(&mut c, PARTS, 2, |p: &ModelPart| p.id).is_none());
        with_record(&mut c, PARTS, 1, |p: &mut ModelPart| {
            p.lods[2].used = 1;
            p.ref_index = -1;
        })
        .expect("part 1");
        assert_eq!(
            read_record(&mut c, PARTS, 1, |p: &ModelPart| (
                p.id,
                p.ref_index,
                p.lods[2].used
            )),
            Some((raw_id, -1, 1))
        );
        assert_eq!(
            c.bus.read_bytes(PARTS, len as usize),
            before,
            "typed until flushed"
        );
        c.flush_objects();
        let mut after = before.clone();
        let p1 = ModelPart::SIZE as usize;
        after[p1 + 0x50..p1 + 0x54].copy_from_slice(&(-1i32).to_le_bytes());
        after[p1 + 0x28..p1 + 0x2c].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(c.bus.read_bytes(PARTS, len as usize), after);
    }

    #[test]
    fn part_index_reads_typed_or_raw() {
        const INDEX: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        c.note_block(INDEX, 0xa);
        c.bus.write32(INDEX + 4, 0xffff_ffff);
        assert_eq!(part_slot(&mut c, INDEX, 1), Some(-1));
        assert_eq!(part_slot(&mut c, INDEX, 2), None);
        assert!(set_part_slot(&mut c, INDEX, 0, 3));
        assert_eq!(part_slot(&mut c, INDEX, 0), Some(3));
        assert_eq!(c.bus.read32(INDEX), 0);
        c.flush_objects();
        assert_eq!(c.bus.read32(INDEX), 3);
    }
}

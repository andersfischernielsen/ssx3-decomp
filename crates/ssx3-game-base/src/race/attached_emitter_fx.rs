//! `cAttachedEmitterFX` (0xa8, `docs/plans/typed-state.md`): the emitters a rider (or the
//! menu's rider preview) has on its bones. `Rider::attached_emitter_fx` (rider `+0x88c`) points
//! to it.
//!
//! What stays guest: the emitters themselves (`cAttachedDynamicEmitter`, 0x210, render data: the
//! words at `+0x6c` only point to them) and the vtable word `+0xa4`.
//!
//! Indices outside the arrays halt with a message: `Update`'s `bone_indices[point]` (real values
//! 0..25) and `DestroyEmitter`'s `emitters[idx]` (real values 0..9).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cAttachedEmitterFX`.
    pub struct AttachedEmitterFx: 0xa8 {
        0x00 =>
            /// `mBonesLookedUp`.
            pub bones_looked_up: u32,
        0x04 =>
            /// `mBoneIndices`: the `RiderModel_FindBone` results, -1 kept.
            pub bone_indices: [i32; 26],
        0x6c =>
            /// `mEmitters`: pointers to the `cAttachedDynamicEmitter`s.
            pub emitters: [u32; 10],
        0x94 =>
            /// `mModel`.
            pub model: u32,
        0x98 =>
            /// `mRider`.
            pub rider: u32,
        0x9c =>
            /// `mFERider`.
            pub fe_rider: u32,
        0xa0 =>
            /// `mDisableSnowTrailSpray`.
            pub disable_snow_trail_spray: u32,
    }
    skip [(0xa4, 4)]
}

/// Read the effect at `fx` (typed when live, else the guest words).
pub fn read_attached_fx<R>(c: &mut Cpu, fx: u32, f: impl FnOnce(&AttachedEmitterFx) -> R) -> R {
    c.read_object(fx, f)
}

/// Change the effect at `fx` (typed when live, else the guest words).
pub fn with_attached_fx<R>(c: &mut Cpu, fx: u32, f: impl FnOnce(&mut AttachedEmitterFx) -> R) -> R {
    c.with_view(fx, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FX: u32 = 0x0010_0000;

    fn pattern() -> Vec<u8> {
        (0..AttachedEmitterFx::SIZE)
            .map(|i| (i * 3 + 7) as u8)
            .collect()
    }

    #[test]
    fn layout() {
        AttachedEmitterFx::check_layout();
    }

    /// Written typed and released, the fields change and the vtable word keeps its bytes.
    #[test]
    fn round_trip_leaves_the_vtable_word_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(FX, &bytes);
        let mut expect = bytes;
        let f = c.object::<AttachedEmitterFx>(FX);
        f.bone_indices[25] = -1;
        f.emitters[9] = 0x0040_0000;
        f.disable_snow_trail_spray = 1;
        expect[0x04 + 25 * 4..0x04 + 26 * 4].copy_from_slice(&(-1i32).to_le_bytes());
        expect[0x6c + 9 * 4..0x6c + 10 * 4].copy_from_slice(&0x0040_0000u32.to_le_bytes());
        expect[0xa0..0xa4].copy_from_slice(&1u32.to_le_bytes());
        // A stray write to the vtable word while the part lives is the guest's, not the part's.
        c.bus.write32(FX + 0xa4, 0x0048_81d0);
        expect[0xa4..0xa8].copy_from_slice(&0x0048_81d0u32.to_le_bytes());
        c.release_object(FX);
        assert_eq!(c.bus.read_bytes(FX, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(FX, &pattern());
        let guest = c.bus.read32(FX + 0x98);
        assert_eq!(read_attached_fx(&mut c, FX, |f| f.rider), guest);
        with_attached_fx(&mut c, FX, |f| f.model = 0x1234);
        assert_eq!(c.bus.read32(FX + 0x94), 0x1234);
        assert_eq!(read_attached_fx(&mut c, FX, |f| f.model), 0x1234);
    }
}

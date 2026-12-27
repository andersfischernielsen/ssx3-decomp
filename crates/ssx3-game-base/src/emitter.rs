//! The particle emitters (`docs/plans/typed-state.md`, `target/gate/native/em/plan.md`): four
//! typed parts of the emitter classes, each keyed at its own address.
//!
//! - [`ParticleEmitter`] (`tParticleEmitter`, 0x150, every byte a field): at `cStaticEmitter + 0x10`,
//!   at `cBaseClass_DynamicEmitter + 0x20`, or alone (the standalone `Board Spark Emitter`).
//! - [`StaticEmitter`]: the own words of `cStaticEmitter`.
//! - [`DynEmitter`]: the own words of `cBaseClass_DynamicEmitter`.
//! - [`ColourEmitter`]: the tail of `cDynamicColourEmitter`.
//!
//! The parts are partial except the particle emitter, so they leave each other's bytes alone.
//!
//! What stays guest: every vptr (`StaticEmitter +0x18c`, `DynEmitter +0x1f8`), both bound boxes
//! (`StaticEmitter +0x160`, `DynEmitter +0x180`: out-pointers of `ComputeDescBounds`), the
//! three particle rings (`DynEmitter::positions`/`velocities` and `ColourEmitter::colours` are
//! only the pointers) and the new[] cookie of the spray block.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;

/// Elements of a `cDynamicSprayFX`.
pub const SPRAY_ELEMENTS: u32 = 10;
/// The distance between two spray elements.
pub const SPRAY_STRIDE: u32 = 0x210;
/// The new[] cookie in front of the spray elements.
pub const NEW_ARRAY_COOKIE: u32 = 0x10;
/// `tParticleEmitter` in a `cBaseClass_DynamicEmitter`.
pub const PARTICLE_IN_DYNAMIC: u32 = 0x20;
/// `tParticleEmitter` in a `cStaticEmitter`.
pub const PARTICLE_IN_STATIC: u32 = 0x10;

ssx3_ee_rt::guest_struct! {
    /// `tParticleEmitter`: the descriptor the draw slots copy whole (21 quads).
    pub struct ParticleEmitter: 0x150 {
        0x00 =>
            /// `NumParticles`.
            pub num_particles: i32,
        0x04 =>
            /// `NumBlur`.
            pub num_blur: i32,
        0x08 =>
            /// `EndTime`: the clock (`AdvanceDescTime` adds dt, `UpdateDescriptor` subtracts the interval).
            pub end_time: f32,
        0x0c =>
            /// `TimeStep`: the interval.
            pub time_step: f32,
        0x10 =>
            /// `SizeR`.
            pub size_r: f32,
        0x14 =>
            /// `LifeR`.
            pub life_r: f32,
        0x18 =>
            /// `Size0`.
            pub size0: f32,
        0x1c =>
            /// `Life0`.
            pub life0: f32,
        0x20 =>
            /// `SizeFinalDelta`.
            pub size_final_delta: f32,
        0x24 =>
            /// `Dummy1..3`.
            pub dummy: [u32; 3],
        0x30 =>
            /// `BlurAlpha`.
            pub blur_alpha: f32,
        0x34 =>
            /// `BlurStep`.
            pub blur_step: f32,
        0x38 =>
            /// `SeedX0, SeedX1`: RNG state (bits).
            pub seed_x: [u32; 2],
        0x40 =>
            /// `SeedV0..2`: RNG state (bits).
            pub seed_v: [u32; 3],
        0x4c =>
            /// `Damp` (not a seed).
            pub damp: f32,
        0x50 =>
            /// `SeedC0, SeedC1`: RNG state (bits).
            pub seed_c: [u32; 2],
        0x58 =>
            /// `SeedSize`: RNG state (bits).
            pub seed_size: u32,
        0x5c =>
            /// `SeedLife`: RNG state (bits).
            pub seed_life: u32,
        0x60 =>
            /// `Force`.
            pub force: [f32; 4],
        0x70 =>
            /// `V0`.
            pub v0: [f32; 4],
        0x80 =>
            /// `Vr0`.
            pub vr0: [f32; 4],
        0x90 =>
            /// `Vr1`.
            pub vr1: [f32; 4],
        0xa0 =>
            /// `Vr2`.
            pub vr2: [f32; 4],
        0xb0 =>
            /// `X0`: the position.
            pub x0: [f32; 4],
        0xc0 =>
            /// `Xr0`.
            pub xr0: [f32; 4],
        0xd0 =>
            /// `Xr1`.
            pub xr1: [f32; 4],
        0xe0 =>
            /// `Xi`: the position step.
            pub xi: [f32; 4],
        0xf0 =>
            /// `C0`.
            pub c0: [f32; 4],
        0x100 =>
            /// `Cr0`.
            pub cr0: [f32; 4],
        0x110 =>
            /// `Cr1`.
            pub cr1: [f32; 4],
        0x120 =>
            /// `Ct`.
            pub ct: [f32; 4],
        0x130 =>
            /// `UpperUV`.
            pub upper_uv: [f32; 4],
        0x140 =>
            /// `LowerUV`.
            pub lower_uv: [f32; 4],
    }
}

impl ParticleEmitter {
    /// The byte offsets of the nine seeds, in the order of `ED_RANDOM_FIELDS`
    /// (`graphicsman_3.rs`): `SeedX0, SeedX1, SeedV0, SeedV1, SeedV2, SeedC0, SeedC1,
    /// SeedSize, SeedLife`.
    pub const SEEDS: [u32; 9] = [0x38, 0x3c, 0x40, 0x44, 0x48, 0x50, 0x54, 0x58, 0x5c];

    /// The seed slot `k` (0..9, the order of [`Self::SEEDS`]).
    pub fn seed_mut(&mut self, k: usize) -> &mut u32 {
        match k {
            0 => &mut self.seed_x[0],
            1 => &mut self.seed_x[1],
            2 => &mut self.seed_v[0],
            3 => &mut self.seed_v[1],
            4 => &mut self.seed_v[2],
            5 => &mut self.seed_c[0],
            6 => &mut self.seed_c[1],
            7 => &mut self.seed_size,
            8 => &mut self.seed_life,
            _ => panic!("ParticleEmitter: seed {k} of 9"),
        }
    }

    /// The 0x150 bytes as 21 little-endian quadwords: what the draw slots copy into the packet.
    pub fn qwords(&self) -> [u128; 21] {
        let mut bytes = [0u8; 0x150];
        fn put<T: GuestField>(bytes: &mut [u8], at: usize, v: &T) {
            v.to_le(&mut bytes[at..]);
        }
        put(&mut bytes, 0x00, &self.num_particles);
        put(&mut bytes, 0x04, &self.num_blur);
        put(&mut bytes, 0x08, &self.end_time);
        put(&mut bytes, 0x0c, &self.time_step);
        put(&mut bytes, 0x10, &self.size_r);
        put(&mut bytes, 0x14, &self.life_r);
        put(&mut bytes, 0x18, &self.size0);
        put(&mut bytes, 0x1c, &self.life0);
        put(&mut bytes, 0x20, &self.size_final_delta);
        put(&mut bytes, 0x24, &self.dummy);
        put(&mut bytes, 0x30, &self.blur_alpha);
        put(&mut bytes, 0x34, &self.blur_step);
        put(&mut bytes, 0x38, &self.seed_x);
        put(&mut bytes, 0x40, &self.seed_v);
        put(&mut bytes, 0x4c, &self.damp);
        put(&mut bytes, 0x50, &self.seed_c);
        put(&mut bytes, 0x58, &self.seed_size);
        put(&mut bytes, 0x5c, &self.seed_life);
        let quads: [(&[f32; 4], usize); 12] = [
            (&self.force, 0x60),
            (&self.v0, 0x70),
            (&self.vr0, 0x80),
            (&self.vr1, 0x90),
            (&self.vr2, 0xa0),
            (&self.x0, 0xb0),
            (&self.xr0, 0xc0),
            (&self.xr1, 0xd0),
            (&self.xi, 0xe0),
            (&self.c0, 0xf0),
            (&self.cr0, 0x100),
            (&self.cr1, 0x110),
        ];
        for (q, at) in quads {
            put(&mut bytes, at, q);
        }
        put(&mut bytes, 0x120, &self.ct);
        put(&mut bytes, 0x130, &self.upper_uv);
        put(&mut bytes, 0x140, &self.lower_uv);
        std::array::from_fn(|i| {
            u128::from_le_bytes(bytes[i * 16..i * 16 + 16].try_into().expect("quadword"))
        })
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cStaticEmitter`'s own words (the `tParticleEmitter` at `+0x10`, the bound box at `+0x160`
    /// and the vptr at `+0x18c` are not its fields).
    pub struct StaticEmitter: 0x190 {
        0x00 =>
            /// `Duration`.
            pub duration: f32,
        0x04 =>
            /// `TextureId`.
            pub texture_id: i32,
        0x08 =>
            /// `BlendMode`.
            pub blend_mode: u32,
        0x0c =>
            /// `m_initialized`.
            pub initialized: u32,
        0x180 =>
            /// `mNumFlipTextures`.
            pub num_flip_textures: i32,
        0x184 =>
            /// `mCurrentFlipTexture`.
            pub current_flip_texture: f32,
        0x188 =>
            /// `mFlipTextureRate`.
            pub flip_texture_rate: f32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cBaseClass_DynamicEmitter`'s own words (the `tParticleEmitter` at `+0x20`, the bound box
    /// at `+0x180` and the vptr at `+0x1f8` are not its fields).
    pub struct DynEmitter: 0x200 {
        0x00 =>
            /// `Duration`.
            pub duration: f32,
        0x04 =>
            /// `TextureId`.
            pub texture_id: i32,
        0x08 =>
            /// `BlendMode`.
            pub blend_mode: u32,
        0x0c =>
            /// `mNumFlipTextures`.
            pub num_flip_textures: i32,
        0x10 =>
            /// `mCurrentFlipTexture`.
            pub current_flip_texture: f32,
        0x14 =>
            /// `mFlipTextureRate`.
            pub flip_texture_rate: f32,
        0x170 =>
            /// `m_initialized`.
            pub initialized: u32,
        0x174 =>
            /// `m_enabled` (the spray reads it at `emitters + 0x174 + i * 0x210`).
            pub enabled: u32,
        0x178 =>
            /// `m_numSubEmitters`: the ring length (`FreeData` stores -1).
            pub num_sub_emitters: i32,
        0x17c =>
            /// `m_subEmitterId`: the ring head.
            pub sub_emitter_id: i32,
        0x1a0 =>
            /// `m_positions`: the guest ring.
            pub positions: u32,
        0x1a4 =>
            /// `m_velocities`: the guest ring.
            pub velocities: u32,
        0x1b0 =>
            /// `m_currPosition`.
            pub curr_position: [f32; 4],
        0x1c0 =>
            /// `m_currVelocity`.
            pub curr_velocity: [f32; 4],
        0x1d0 =>
            /// `m_currColour`.
            pub curr_colour: [f32; 4],
        0x1e0 =>
            /// `m_enabledCount`: the live count.
            pub enabled_count: i32,
        0x1e4 =>
            /// `mDrawState`'s bit groups.
            pub draw_bits: [u32; 4],
        0x1f4 =>
            /// `mDrawState`'s ids.
            pub draw_ids: [u16; 2],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The tail of `cDynamicColourEmitter` (`+0x00..0x200` is the [`DynEmitter`] part and the
    /// particle emitter).
    pub struct ColourEmitter: 0x210 {
        0x200 =>
            /// `m_IsAvalanche`.
            pub is_avalanche: u32,
        0x204 =>
            /// `m_colours`: the guest ring.
            pub colours: u32,
    }
    skip [(0x00, 0x200)]
    partial: true
}

/// Read the particle emitter at `at` (typed when live, else the guest words).
pub fn read_particle_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&ParticleEmitter) -> R) -> R {
    c.read_object(at, f)
}

/// Change the particle emitter at `at` (typed when live, else the guest words).
pub fn with_particle_emitter<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut ParticleEmitter) -> R,
) -> R {
    c.with_view(at, f)
}

/// Read the static emitter at `at` (typed when live, else the guest words).
pub fn read_static_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&StaticEmitter) -> R) -> R {
    c.read_object(at, f)
}

/// Change the static emitter at `at` (typed when live, else the guest words).
pub fn with_static_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut StaticEmitter) -> R) -> R {
    c.with_view(at, f)
}

/// Read the dynamic emitter at `at` (typed when live, else the guest words).
pub fn read_dyn_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&DynEmitter) -> R) -> R {
    c.read_object(at, f)
}

/// Change the dynamic emitter at `at` (typed when live, else the guest words).
pub fn with_dyn_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut DynEmitter) -> R) -> R {
    c.with_view(at, f)
}

/// Read the colour emitter tail of the emitter at `at` (typed when live, else the guest words).
pub fn read_colour_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&ColourEmitter) -> R) -> R {
    c.read_object(at, f)
}

/// Change the colour emitter tail of the emitter at `at` (typed when live, else the guest words).
pub fn with_colour_emitter<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut ColourEmitter) -> R) -> R {
    c.with_view(at, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn layouts() {
        ParticleEmitter::check_layout();
        StaticEmitter::check_layout();
        DynEmitter::check_layout();
        ColourEmitter::check_layout();
        // Every byte of the particle emitter is a field.
        let named: usize = ParticleEmitter::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, 0x150);
        assert_eq!(PARTICLE_IN_DYNAMIC + 0x150, 0x170);
        assert_eq!(PARTICLE_IN_STATIC + 0x150, 0x160);
        assert_eq!(NEW_ARRAY_COOKIE + SPRAY_ELEMENTS * SPRAY_STRIDE, 0x14b0);
    }

    #[test]
    fn seeds_are_in_the_random_field_order() {
        let mut p =
            <ParticleEmitter as ssx3_ee_rt::GuestObject>::load(&mut ssx3_ee_rt::Bus::default(), 0);
        for k in 0..9 {
            *p.seed_mut(k) = 0x100 + k as u32;
        }
        let q = p.qwords();
        for (k, off) in ParticleEmitter::SEEDS.iter().enumerate() {
            let word = (q[*off as usize / 16] >> (8 * (*off as usize % 16))) as u32;
            assert_eq!(word, 0x100 + k as u32);
        }
    }

    /// The four parts on one 0x210 block change their own words and nothing else.
    #[test]
    fn parts_leave_their_neighbours_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern(0x210);
        c.bus.write_bytes(E, &bytes);
        let mut expect = bytes;
        let mut put = |at: u32, v: u32| {
            expect[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
        };

        let d = c.object::<DynEmitter>(E);
        d.duration = 2.5;
        d.enabled = 1;
        d.num_sub_emitters = -1;
        d.curr_colour = [1.0, 2.0, 3.0, 4.0];
        d.draw_bits[2] = 0xdead_beef;
        d.draw_ids = [0xffff, 0x1234];
        put(0x00, 2.5f32.to_bits());
        put(0x174, 1);
        put(0x178, -1i32 as u32);
        for (i, v) in [1.0f32, 2.0, 3.0, 4.0].iter().enumerate() {
            put(0x1d0 + 4 * i as u32, v.to_bits());
        }
        put(0x1e4 + 8, 0xdead_beef);
        put(0x1f4, 0x1234_ffff);

        let p = c.object::<ParticleEmitter>(E + PARTICLE_IN_DYNAMIC);
        p.num_particles = 7;
        *p.seed_mut(8) = 99;
        p.lower_uv = [9.0, 8.0, 7.0, 6.0];
        put(0x20, 7);
        put(0x20 + 0x5c, 99);
        for (i, v) in [9.0f32, 8.0, 7.0, 6.0].iter().enumerate() {
            put(0x20 + 0x140 + 4 * i as u32, v.to_bits());
        }

        let k = c.object::<ColourEmitter>(E);
        k.is_avalanche = 1;
        k.colours = 0x4242;
        put(0x200, 1);
        put(0x204, 0x4242);

        c.flush_objects();
        assert_eq!(c.bus.read_bytes(E, expect.len()), expect);
    }

    /// A static emitter: its own words and the particle emitter at `+0x10`.
    #[test]
    fn a_static_emitter_leaves_its_particle_emitter_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern(0x190);
        c.bus.write_bytes(E, &bytes);
        let mut expect = bytes;
        let s = c.object::<StaticEmitter>(E);
        s.initialized = 1;
        s.flip_texture_rate = 0.5;
        expect[0x0c..0x10].copy_from_slice(&1u32.to_le_bytes());
        expect[0x188..0x18c].copy_from_slice(&0.5f32.to_bits().to_le_bytes());
        let p = c.object::<ParticleEmitter>(E + PARTICLE_IN_STATIC);
        p.x0[2] = 3.0;
        expect[0x10 + 0xb8..0x10 + 0xbc].copy_from_slice(&3.0f32.to_bits().to_le_bytes());
        c.flush_objects();
        assert_eq!(c.bus.read_bytes(E, expect.len()), expect);
    }

    /// The byte image equals the guest bytes, after a store too.
    #[test]
    fn qwords_equal_the_guest_bytes() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(E, &pattern(0x150));
        let p = c.object::<ParticleEmitter>(E);
        p.end_time = 1.25;
        p.c0 = [0.1, 0.2, 0.3, 0.4];
        *p.seed_mut(4) = 0x3f80_1234;
        let q = p.qwords();
        c.flush_objects();
        let guest = c.bus.read_bytes(E, 0x150);
        let image: Vec<u8> = q.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(image, guest);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(E, &pattern(0x210));
        let guest = c.bus.read32(E + 0x1e0);
        assert_eq!(
            read_dyn_emitter(&mut c, E, |d| d.enabled_count as u32),
            guest
        );
        let guest = c.bus.read32(E + 0x20 + 0x4c);
        assert_eq!(
            read_particle_emitter(&mut c, E + 0x20, |p| p.damp.to_bits()),
            guest
        );
        let guest = c.bus.read32(E + 0x180);
        assert_eq!(
            read_static_emitter(&mut c, E, |s| s.num_flip_textures as u32),
            guest
        );
        let guest = c.bus.read32(E + 0x204);
        assert_eq!(read_colour_emitter(&mut c, E, |k| k.colours), guest);
        with_dyn_emitter(&mut c, E, |d| d.enabled = 5);
        assert_eq!(c.bus.read32(E + 0x174), 5);
        with_colour_emitter(&mut c, E, |k| k.is_avalanche = 1);
        assert_eq!(c.bus.read32(E + 0x200), 1);
        with_particle_emitter(&mut c, E + 0x20, |p| p.num_blur = 3);
        assert_eq!(c.bus.read32(E + 0x24), 3);
        with_static_emitter(&mut c, E, |s| s.blend_mode = 2);
        assert_eq!(c.bus.read32(E + 8), 2);
    }
}

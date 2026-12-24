//! The terrain's base layer and its lightmap as one draw.
//!
//! The game draws a Bezier patch opaque, then the same triangles again with
//! UV2 and the blend `(Cd - Cs)·As`: a lightmap that darkens by its colour
//! and brightens by its alpha, As up to 2. Blend factors stop at 1, so
//! `draw::plans` draws that pass at half strength and doubles the result:
//! three draws of every patch, and the halving loses the result's low bit.
//! Here the pair is recognised and drawn once (`gpuvu/terrain_layers.wgsl`):
//! both textures sampled, blended in the shader as the GS does.
//!
//! The lightmap pass comes in two shapes (`ssx3_render::mat1`): the ST
//! rewrite re-kicks the base draw's strips (not its clipped fans) with
//! `ST := UV2·q`; the full re-draw draws everything again from a copy of the
//! positions with UV2 as the UVs.

use crate::draw::{BatchU, PipeKey};
use crate::gs::{ARENA_BIT, GpuBatch, GpuFrame, gpu_params};
use ssx3_render::bezier::gpu::{DATA_STRIDE, FANS, STRIPS, uni};
use ssx3_render::gpu::Program;

/// Batch flag bits (`draw.wgsl` `Batch::flags`).
const TME: u32 = 1;
const TCC: u32 = 2;
const HALF_STRENGTH: u32 = 512;
/// Snow glints: the base layer's.
const GLINTS: u32 = 2048;

/// One draw of a batch as the pairing reads it: its pipeline and uniforms.
pub type Draw = (PipeKey, BatchU);

/// One of the frame's draws as [`pairs`] reads it.
#[derive(Clone, Copy)]
pub struct Item {
    /// Its batch (`Gs::batches`).
    pub batch: usize,
    pub draw: Draw,
    /// Drawn into the main target.
    pub main: bool,
    /// HUD or one of the game's post passes (the renderer's own passes go
    /// before the first of them: a pair must not straddle that).
    pub overlay: bool,
    /// The renderer's lighting paths it takes (`draw::lit_paths`).
    pub lit: u32,
    pub textured: bool,
    pub scissor: Option<[u32; 4]>,
}

/// The base draws (their index) of the terrain pairs among the frame's
/// `count` draws, each with how the pair is drawn. A pair is a batch of one
/// draw followed by the next batch's two draws, all plain terrain draws of
/// the main target with one scissor, which [`three_draws`] and `geometry`
/// (given the two batches) take.
pub fn pairs(
    count: usize,
    item: impl Fn(usize) -> Item,
    geometry: impl Fn(usize, usize) -> Option<Fused>,
) -> Vec<(usize, Fused)> {
    let mut found = Vec::new();
    let mut k = 0;
    while k + 2 < count {
        let [base, half, double] = [item(k), item(k + 1), item(k + 2)];
        // (A batch's draws are consecutive: each of the two batches whole.)
        let whole = (k == 0 || item(k - 1).batch != base.batch)
            && half.batch == base.batch + 1
            && double.batch == half.batch
            && (k + 3 == count || item(k + 3).batch != double.batch);
        let plain = |it: &Item| {
            it.main && !it.overlay && it.lit == 0 && it.textured && it.scissor == base.scissor
        };
        let fused = (whole
            && [base, half, double].iter().all(plain)
            && three_draws(base.draw, half.draw, double.draw))
        .then(|| geometry(base.batch, half.batch))
        .flatten();
        match fused {
            Some(fused) => {
                found.push((k, fused));
                k += 3;
            }
            None => k += 1,
        }
    }
    found
}

/// Whether `base` is the terrain's opaque base draw (the texture modulated
/// by the vertex colour, written as it is with its alpha) and `half`,
/// `double` the two draws of `(Cd - Cs)·As`, colour only: nothing else of
/// the batch flags (no fog, FBA, destination alpha test, depth fog, render
/// target texture or renderer lighting).
fn three_draws(base: Draw, half: Draw, double: Draw) -> bool {
    use wgpu::BlendFactor as F;
    use wgpu::BlendOperation as O;
    // (The lightmap pass passes exactly where the base draw wrote.)
    let depth = wgpu::CompareFunction::GreaterEqual;
    let key = |blend, depth_write, write| PipeKey {
        blend: Some(blend),
        depth,
        depth_write,
        write,
    };
    let textured =
        |u: &BatchU, extra: u32| u.flags == TME | TCC | extra && (u.tfx, u.side) == (0, 0);
    let ((bk, bu), (hk, hu), (dk, du)) = (base, half, double);
    bk == key((F::One, F::Zero, O::Add), true, 0xf)
        && (textured(&bu, 0) || textured(&bu, GLINTS))
        && (bu.src_mode, bu.cs_a, bu.cs_b) == (1, 0.0, 1.0)
        && hk == key((F::One, F::SrcAlpha, O::ReverseSubtract), false, 7)
        && textured(&hu, HALF_STRENGTH)
        && (hu.src_mode, hu.c_kind, hu.cs_a, hu.cs_b) == (1, 0, -1.0, 0.0)
        && dk == key((F::Dst, F::One, O::Add), true, 7)
        && (du.src_mode, du.c_kind, du.fix) == (2, 2, 1.0)
}

/// A base batch and its lightmap batch as draws: vertex ranges (first,
/// count) of the frame's GPU draw.
#[derive(Debug, PartialEq, Eq)]
pub struct Fused {
    /// The base batch's clipped fans, drawn as they were (the ST rewrite
    /// does not redraw them).
    pub base_fans: Option<(u32, u32)>,
    /// The lightmap batch, drawn with both layers.
    pub layers: (u32, u32),
}

/// One call's record in [`GpuFrame::call_start`] (the layout `Gs::gpu_draw`
/// writes and gpuvu.wgsl `call_of`, `call_index` and `uq` read).
#[derive(Clone, Copy)]
struct Call<'a> {
    frame: &'a GpuFrame,
    index: usize,
}

impl Call<'_> {
    fn record(&self, word: usize) -> u32 {
        self.frame.call_start[1 + 5 * self.index + word]
    }
    fn first_vertex(&self) -> u32 {
        self.record(0)
    }
    fn index_mode(&self) -> u32 {
        self.record(2)
    }
    /// Uniform qword `i` (gpuvu.wgsl `uq`).
    fn uniform(&self, i: usize) -> [u32; 4] {
        let base = self.record(3) as usize;
        if i >= ssx3_render::gpu::GS_PARAMS {
            return self.frame.calls[base + i - ssx3_render::gpu::GS_PARAMS];
        }
        if i >= self.record(4) as usize {
            return [0; 4];
        }
        self.frame.calls[base + 4 + i]
    }
    fn info(&self) -> [u32; 4] {
        self.uniform(uni::INFO)
    }
    fn indices(&self) -> &[u32] {
        let end = if self.index + 1 < self.frame.call_start[0] as usize {
            Call {
                index: self.index + 1,
                ..*self
            }
            .record(1) as usize
        } else {
            self.frame.indices.len()
        };
        &self.frame.indices[self.record(1) as usize..end]
    }
    /// The data its positions come from (bezier.wgsl `src`).
    fn positions(&self) -> u32 {
        let misc = self.uniform(gpu_params::MISC);
        if self.info()[3] != 0 {
            misc[2]
        } else {
            misc[1]
        }
    }
    /// Whether `other` draws the same triangles from the same transform,
    /// colour and GS vertex setup (its texture coordinates aside).
    fn same_triangles(&self, other: &Call) -> bool {
        let (a, b) = (
            self.uniform(gpu_params::MISC),
            other.uniform(gpu_params::MISC),
        );
        self.index_mode() == other.index_mode()
            && self.indices() == other.indices()
            && (0..=uni::COLOUR).all(|i| self.uniform(i) == other.uniform(i))
            && self.uniform(gpu_params::OFFSET) == other.uniform(gpu_params::OFFSET)
            && self.uniform(gpu_params::TEX) == other.uniform(gpu_params::TEX)
            // (Fog and the vertex register; the rest is where the data is.)
            && (a[0], a[3]) == (b[0], b[3])
    }
}

/// The most calls of a batch [`calls`] lists: one more than a pair's batch
/// has (its strips, with its clipped fans before them if any).
const CALLS: usize = 3;

/// The calls a batch joins (`Gs::gpu_draw`), in order: the first [`CALLS`]
/// of them and how many those are.
fn calls<'a>(frame: &'a GpuFrame, batch: &GpuBatch) -> ([Call<'a>; CALLS], usize) {
    let count = frame.call_start.first().map_or(0, |&n| n as usize);
    let mut list = [Call { frame, index: 0 }; CALLS];
    let mut n = 0;
    let joined = (batch.call as usize..count)
        .map(|index| Call { frame, index })
        .take_while(|c| c.first_vertex() < batch.first + batch.count);
    for c in joined.take(CALLS) {
        list[n] = c;
        n += 1;
    }
    (list, n)
}

/// Whether batch `light` draws batch `base`'s strips again with UV2: the
/// same triangles from the same positions through the same transform.
pub fn geometry(frame: &GpuFrame, base: &GpuBatch, light: &GpuBatch) -> Option<Fused> {
    if base.program != Program::Bezier || light.program != Program::Bezier {
        return None;
    }
    let ((bc, bn), (lc, ln)) = (calls(frame, base), calls(frame, light));
    // A patch: its strips, with its clipped fans before them if any. (Not
    // one with [`CALLS`] calls or more: nothing below takes three.)
    let (bc, lc) = (&bc[..bn], &lc[..ln]);
    if bn == CALLS || ln == CALLS {
        return None;
    }
    let (strips, light_strips) = (*bc.last()?, *lc.last()?);
    let fans = match bc[..] {
        [_] => None,
        [fans, _] if fans.info()[0] == FANS => Some(fans),
        _ => return None,
    };
    let (info, light_info) = (strips.info(), light_strips.info());
    // The base draw has its own UVs; both have the same vertices.
    if info[0] != STRIPS || info[1] != 0 || light_info[0] != STRIPS || info[2] != light_info[2] {
        return None;
    }
    if !strips.same_triangles(&light_strips) {
        return None;
    }
    let layers = (light.first, light.count);
    let (data, light_data) = (strips.positions(), light_strips.positions());
    // (The ST rewrite or not: as bezier.wgsl and terrain_layers.wgsl tell.)
    if light_info[1] != 0 {
        // The ST rewrite: one call on the base draw's own data.
        return (lc.len() == 1 && data == light_data).then_some(Fused {
            base_fans: fans.map(|_| (base.first, strips.first_vertex() - base.first)),
            layers,
        });
    }
    // The full re-draw: the base batch's calls again, their data a copy of
    // its positions right after it (terrain_layers.wgsl `layers_base_stq`
    // finds the base draw's UVs from there: keep the two in sync).
    let vertices = info[2] as usize;
    let (at, light_at) = (data as usize, light_data as usize);
    if (data | light_data) & ARENA_BIT != 0
        || light_at != at + DATA_STRIDE * vertices
        || light_at + DATA_STRIDE * vertices > frame.data.len()
        || (0..vertices)
            .any(|v| frame.data[at + DATA_STRIDE * v] != frame.data[light_at + DATA_STRIDE * v])
    {
        return None;
    }
    let same_fans = match (fans, lc) {
        (None, [_]) => true,
        (Some(fans), [light_fans, _]) => {
            fans.info() == light_fans.info()
                && fans.info()[2] == info[2]
                && fans.same_triangles(light_fans)
                && fans.positions() == data
                && light_fans.positions() == light_data
        }
        _ => false,
    };
    same_fans.then_some(Fused {
        base_fans: None,
        layers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw;
    use crate::gs::{Ctx, DrawState};
    use ssx3_render::gpu::GS_PARAMS;

    const SIZE: (u32, u32) = (512, 448);
    /// PRIM: TME, ABE; FGE.
    const PRIM: u32 = 1 << 4 | 1 << 6;
    const FGE: u32 = 1 << 5;
    /// TEX0: TCC, TFX modulate.
    const TEX0: u64 = 1 << 34;
    /// TEST: ATE with ATST always, ZTE with ZTST GEQUAL (the terrain's).
    const TEST: u64 = 0x5_1143;
    /// ALPHA: Cs; (Cd - Cs)·As.
    const OPAQUE: u64 = 0x2a;
    const LIGHTMAP: u64 = 0x81;
    /// FRAME's FBMSK: the alpha kept.
    const KEEP_ALPHA: u64 = 0xff00_0000 << 32;

    fn state(prim: u32, alpha: u64, frame: u64, test: u64) -> DrawState {
        DrawState {
            prim,
            ctx: Ctx {
                tex0: TEX0,
                alpha,
                frame,
                test,
                ..Default::default()
            },
            texa: 0,
            fogcol: 0,
            tex: None,
            target: 0,
        }
    }

    /// The draws of a base batch and a lightmap batch whose As reaches
    /// `as_max`, as the pairing takes them (or why it cannot: the count).
    fn draws(
        base: &DrawState,
        light: &DrawState,
        as_max: f32,
    ) -> Result<[Draw; 3], (usize, usize)> {
        let b: Vec<_> = draw::plans(base, SIZE, None, 128.0).collect();
        let l: Vec<_> = draw::plans(light, SIZE, None, as_max).collect();
        match (&b[..], &l[..]) {
            ([b], [h, d]) => Ok([(b.key, b.u), (h.key, h.u), (d.key, d.u)]),
            _ => Err((b.len(), l.len())),
        }
    }

    fn terrain() -> (DrawState, DrawState) {
        (
            state(PRIM, OPAQUE, 0, TEST),
            state(PRIM, LIGHTMAP, KEEP_ALPHA, TEST),
        )
    }

    #[test]
    fn the_terrain_passes_pair() {
        let (base, light) = terrain();
        let [b, h, d] = draws(&base, &light, 212.0).unwrap();
        assert!(three_draws(b, h, d));
        // With snow glints on the base layer too, not on the lightmap.
        let glints = |(k, u): Draw| {
            (
                k,
                BatchU {
                    flags: u.flags | GLINTS,
                    ..u
                },
            )
        };
        assert!(three_draws(glints(b), h, d));
        assert!(!three_draws(glints(b), glints(h), d));
    }

    #[test]
    fn other_states_are_drawn_as_before() {
        let (base, light) = terrain();
        // A lightmap whose As stays within 1.0 is one draw.
        assert_eq!(draws(&base, &light, 128.0).map(|_| ()), Err((1, 1)));
        // An alpha test that rejects pixels splits the base batch.
        let tested = state(PRIM, OPAQUE, 0, TEST & !0xe | 6 << 1);
        assert_eq!(draws(&tested, &light, 212.0).map(|_| ()), Err((2, 2)));
        let refused = |base: &DrawState, light: &DrawState| {
            let [b, h, d] = draws(base, light, 212.0).unwrap();
            !three_draws(b, h, d)
        };
        // Fog on either layer.
        assert!(refused(&state(PRIM | FGE, OPAQUE, 0, TEST), &light));
        assert!(refused(
            &base,
            &state(PRIM | FGE, LIGHTMAP, KEEP_ALPHA, TEST)
        ));
        // A base draw that blends (Cs·As + Cd·(1 - As)).
        assert!(refused(&state(PRIM, 0x44, 0, TEST), &light));
        // A base draw that keeps the frame's alpha.
        assert!(refused(&state(PRIM, OPAQUE, KEEP_ALPHA, TEST), &light));
        // ZTST GREATER: the lightmap pass would not pass where the base wrote.
        let greater = TEST | 3 << 17;
        assert!(refused(
            &state(PRIM, OPAQUE, 0, greater),
            &state(PRIM, LIGHTMAP, KEEP_ALPHA, greater)
        ));
        // Flags the renderer adds: a frame or render-target texture, the
        // destination alpha test, depth fog, lighting.
        let [b, h, d] = draws(&base, &light, 212.0).unwrap();
        for flag in [16, 64, 256, 4096, 16384, 32768] {
            let with = |(k, u): Draw| {
                (
                    k,
                    BatchU {
                        flags: u.flags | flag,
                        ..u
                    },
                )
            };
            assert!(
                !three_draws(with(b), h, d) && !three_draws(b, with(h), d),
                "{flag}"
            );
        }
    }

    /// The frame's draws around one terrain pair: another draw, the base
    /// batch (1), the lightmap batch (2), another draw.
    fn frame_items() -> Vec<Item> {
        let (base, light) = terrain();
        let [b, h, d] = draws(&base, &light, 212.0).unwrap();
        let item = |batch, draw| Item {
            batch,
            draw,
            main: true,
            overlay: false,
            lit: 0,
            textured: true,
            scissor: Some([0, 0, 512, 448]),
        };
        vec![item(0, b), item(1, b), item(2, h), item(2, d), item(3, b)]
    }

    /// The base draws of the pairs [`pairs`] finds among `items` when
    /// every two batches' geometry fits.
    fn paired(items: &[Item]) -> Vec<usize> {
        let fits = |_, _| {
            Some(Fused {
                base_fans: None,
                layers: (0, 0),
            })
        };
        let found = pairs(items.len(), |k| items[k], fits);
        found.into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn a_pair_is_two_whole_adjacent_batches() {
        let items = frame_items();
        assert_eq!(paired(&items), [1]);
        // The geometry is asked about the two batches, and decides.
        let asked = std::cell::Cell::new((0, 0));
        let none = pairs(
            items.len(),
            |k| items[k],
            |base, light| {
                asked.set((base, light));
                None
            },
        );
        assert!(none.is_empty());
        assert_eq!(asked.get(), (1, 2));
        // Any of the three draws elsewhere, differently lit or scissored.
        for k in 1..=3 {
            let with = |edit: fn(&mut Item)| {
                let mut items = frame_items();
                edit(&mut items[k]);
                paired(&items)
            };
            assert!(with(|it| it.main = false).is_empty(), "{k}");
            assert!(with(|it| it.overlay = true).is_empty(), "{k}");
            assert!(with(|it| it.lit = 1).is_empty(), "{k}");
            assert!(with(|it| it.textured = false).is_empty(), "{k}");
            assert!(with(|it| it.scissor = None).is_empty(), "{k}");
        }
        // Batches that are not whole or not adjacent: a draw of the base
        // batch before it, one of the lightmap batch after the doubling
        // draw, another batch's draw between the two.
        let moved = |edit: fn(&mut Vec<Item>)| {
            let mut items = frame_items();
            edit(&mut items);
            paired(&items)
        };
        assert!(moved(|items| items[0].batch = 1).is_empty());
        assert!(moved(|items| items[4].batch = 2).is_empty());
        assert!(
            moved(|items| {
                for it in &mut items[2..] {
                    it.batch += 1;
                }
            })
            .is_empty()
        );
        // Too few draws left for a pair.
        assert!(paired(&frame_items()[..3]).is_empty());
    }

    /// The body of function `name` of terrain_layers.wgsl as constant
    /// declarations: its `let`s as `const`s, its result as `const out`.
    fn const_body(name: &str) -> String {
        let source = include_str!("gpuvu/terrain_layers.wgsl").replace("\r\n", "\n");
        let function = &source[source.find(&format!("fn {name}(")).expect(name)..];
        let body = &function[function.find("{\n").unwrap() + 2..function.find("\n}\n").unwrap()];
        let statements = body.lines().map(str::trim_start);
        assert!(
            statements
                .clone()
                .all(|l| l.starts_with("let ") || l.starts_with("return ")),
            "{name}: `let`s and a `return` only"
        );
        statements
            .map(|l| {
                l.replacen("let ", "const ", 1)
                    .replacen("return ", "const out = ", 1)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether wgpu's shader front end accepts `cases` (functions of
    /// constant declarations and `const_assert`s: it evaluates them).
    fn holds(cases: &str) -> bool {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (dev, _queue) = wgpu::Device::noop(&Default::default());
        let failed = std::sync::Arc::new(AtomicBool::new(false));
        let seen = failed.clone();
        dev.on_uncaptured_error(std::sync::Arc::new(move |_| {
            seen.store(true, Ordering::Relaxed)
        }));
        let eps = include_str!("draw.wgsl")
            .lines()
            .find(|l| l.starts_with("const COL_EPS"))
            .expect("COL_EPS");
        let _module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(format!("{eps}\n{cases}").into()),
        });
        !failed.load(Ordering::Relaxed)
    }

    /// The GS's blend: ((Cd - Cs)·As) >> 7, clamped (COLCLAMP).
    fn gs_blend(cd: i32, cs: i32, alpha: i32) -> i32 {
        (((cd - cs) * alpha) >> 7).clamp(0, 255)
    }

    /// `const_assert`s that terrain_layers.wgsl `layers_blend` gives
    /// `expected(cd, cs, alpha)` per channel: every alpha, with colours
    /// that clamp at both ends, differ by one and land between two levels.
    fn blend_cases(expected: fn(i32, i32, i32) -> i32) -> String {
        let body = const_body("layers_blend");
        let colours = [
            ([255, 200, 0], [0, 59, 255]),
            ([129, 128, 64], [0, 1, 65]),
            ([233, 234, 10], [169, 170, 9]),
            ([255, 255, 1], [127, 126, 0]),
        ];
        let v = |c: [i32; 3]| format!("vec3<f32>({}.0, {}.0, {}.0)", c[0], c[1], c[2]);
        let mut cases = String::new();
        for alpha in 0..=255 {
            for (n, (cd, cs)) in colours.iter().enumerate() {
                let want: [i32; 3] = std::array::from_fn(|c| expected(cd[c], cs[c], alpha));
                cases += &format!(
                    "fn blend_{alpha}_{n}() {{\nconst cd = {};\nconst cs = {};\nconst a = {alpha}.0f;\n{body}\nconst_assert all(out == {});\n}}\n",
                    v(*cd),
                    v(*cs),
                    v(want)
                );
            }
        }
        cases
    }

    #[test]
    fn the_shader_blend_is_the_gs_blend() {
        assert!(holds(&blend_cases(gs_blend)));
        // (The check can fail: the result rounded to nearest is refused.)
        assert!(!holds(&blend_cases(|cd, cs, alpha| {
            (((cd - cs) * alpha + 64) >> 7).clamp(0, 255)
        })));
    }

    #[test]
    fn the_shader_modulates_as_the_gs() {
        // TFX modulate with TCC: (texel · vertex colour) >> 7, at most 255.
        let body = const_body("layers_texel");
        let pairs = [
            (255, 128),
            (200, 128),
            (255, 255),
            (100, 64),
            (1, 127),
            (0, 255),
            (129, 129),
        ];
        let mut cases = String::new();
        for (n, (texel, colour)) in pairs.into_iter().enumerate() {
            let want = ((texel * colour) >> 7).min(255);
            cases += &format!(
                "fn texel_{n}() {{\nconst ts = vec4<f32>({texel}.0 / 255.0);\nconst col = vec4<f32>({colour}.0);\n{body}\nconst_assert all(out == vec4<f32>({want}.0));\n}}\n"
            );
        }
        assert!(holds(&cases));
        assert!(!holds(&cases.replacen(
            "== vec4<f32>(255.0)",
            "== vec4<f32>(254.0)",
            1
        )));
    }

    /// A frame's GPU calls built by hand.
    #[derive(Default)]
    struct Frame {
        gpu: GpuFrame,
    }

    /// A Bezier call's uniforms: the matrix scale and `info`
    /// (`bezier::gpu::uni::INFO`), drawing from data at `positions`.
    struct CallSpec {
        scale: f32,
        info: [u32; 4],
        own_data: u32,
        positions: u32,
        indices: Vec<u32>,
    }

    impl Frame {
        /// Appends `vertices` vertices of data (position, UV, normal) whose
        /// positions start at `seed`; returns where.
        fn data(&mut self, vertices: u32, seed: u32) -> u32 {
            let at = self.gpu.data.len() as u32;
            for v in 0..vertices {
                self.gpu.data.push([seed + v, 1, 2, 3]);
                self.gpu.data.push([at + v; 4]);
                self.gpu.data.push([0; 4]);
            }
            at
        }

        fn call(&mut self, spec: CallSpec) {
            let g = &mut self.gpu;
            if g.call_start.is_empty() {
                g.call_start.push(0);
            }
            let mode = if spec.info[0] == FANS {
                ssx3_render::gpu::tri_mode(21, 5)
            } else {
                ssx3_render::gpu::tri_mode(3, 2)
            };
            g.call_start.extend_from_slice(&[
                g.verts,
                g.indices.len() as u32,
                mode,
                g.calls.len() as u32,
                uni::INFO as u32 + 1,
            ]);
            g.call_start[0] += 1;
            g.verts += spec.indices.len() as u32 * (mode >> 8);
            g.indices.extend_from_slice(&spec.indices);
            let mut gs = [[0u32; 4]; 4];
            gs[gpu_params::MISC - GS_PARAMS] = [0, spec.own_data, spec.positions, 5];
            g.calls.extend_from_slice(&gs);
            let mut program = [[0u32; 4]; uni::INFO + 1];
            program[uni::MATRIX] = [spec.scale.to_bits(), 0, 0, 0];
            program[uni::COLOUR] = [128; 4];
            program[uni::INFO] = spec.info;
            g.calls.extend_from_slice(&program);
        }

        /// The batch of the calls from `first_call` on.
        fn batch(&self, first_call: u32) -> GpuBatch {
            let first = self.gpu.call_start[1 + 5 * first_call as usize];
            GpuBatch {
                program: Program::Bezier,
                call: first_call,
                first,
                count: self.gpu.verts - first,
                alpha_max: 128.0,
                bounds: None,
            }
        }
    }

    const VERTICES: u32 = 8;

    fn strips(info_st: u32, reuse: u32, own_data: u32, positions: u32) -> CallSpec {
        CallSpec {
            scale: 1.0,
            info: [STRIPS, info_st, VERTICES, reuse],
            own_data,
            positions,
            indices: vec![2, 3, 4, 5, 6, 7],
        }
    }

    fn fans(own_data: u32) -> CallSpec {
        CallSpec {
            scale: 1.0,
            info: [FANS, 0, VERTICES, 0],
            own_data,
            positions: 0,
            indices: vec![2, 3],
        }
    }

    #[test]
    fn an_st_rewrite_is_fused_after_the_base_fans() {
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(fans(data));
        f.call(strips(0, 1, 0, data));
        let base = f.batch(0);
        let uv2 = f.data(VERTICES, 900);
        f.call(strips(1, 1, uv2, data));
        let light = f.batch(2);
        let fan_vertices = 2 * 21;
        assert_eq!(
            geometry(&f.gpu, &base, &light),
            Some(Fused {
                base_fans: Some((0, fan_vertices)),
                layers: (light.first, 18),
            })
        );
        // Without fans the base batch goes entirely.
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(strips(0, 0, data, 0));
        let base = f.batch(0);
        let uv2 = f.data(VERTICES, 900);
        f.call(strips(1, 1, uv2, data));
        let fused = geometry(&f.gpu, &base, &f.batch(1)).unwrap();
        assert_eq!(fused.base_fans, None);
    }

    /// A base batch (fans, strips) and its full re-draw; `light` edits the
    /// re-draw's strips call, `moved` shifts one of its positions.
    fn full_redraw(light: impl Fn(&mut CallSpec), moved: bool, gap: bool) -> Option<Fused> {
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(fans(data));
        f.call(strips(0, 1, 0, data));
        let base = f.batch(0);
        if gap {
            f.data(1, 0);
        }
        let copy = f.data(VERTICES, 100);
        if moved {
            f.gpu.data[copy as usize + DATA_STRIDE][0] += 1;
        }
        f.call(fans(copy));
        let mut spec = strips(0, 1, 0, copy);
        light(&mut spec);
        f.call(spec);
        let light = f.batch(2);
        geometry(&f.gpu, &base, &light)
    }

    #[test]
    fn a_full_redraw_is_fused_whole() {
        let fused = full_redraw(|_| {}, false, false).unwrap();
        assert_eq!(fused.base_fans, None);
        assert_eq!(fused.layers, (2 * 21 + 18, 2 * 21 + 18));
    }

    #[test]
    fn other_geometry_is_drawn_as_before() {
        // Another transform, other triangles, moved positions, and data
        // that is not right after the base draw's.
        assert_eq!(full_redraw(|c| c.scale = 2.0, false, false), None);
        assert_eq!(full_redraw(|c| c.indices[0] = 3, false, false), None);
        assert_eq!(full_redraw(|_| {}, true, false), None);
        assert_eq!(full_redraw(|_| {}, false, true), None);
        // An ST rewrite of another draw's data.
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(strips(0, 0, data, 0));
        let base = f.batch(0);
        let other = f.data(VERTICES, 100);
        let uv2 = f.data(VERTICES, 900);
        f.call(strips(1, 1, uv2, other));
        assert_eq!(geometry(&f.gpu, &base, &f.batch(1)), None);
    }

    #[test]
    fn more_states_are_drawn_as_before() {
        let (base, light) = terrain();
        let refused = |base: &DrawState, light: &DrawState| {
            let [b, h, d] = draws(base, light, 212.0).unwrap();
            !three_draws(b, h, d)
        };
        let with = |st: &DrawState, edit: fn(&mut DrawState)| {
            let mut st = st.clone();
            edit(&mut st);
            st
        };
        // An alpha test whose failing pixels keep the frame (AFAIL KEEP) is one
        // draw of the passing side: only `side` tells.
        let keep = state(PRIM, OPAQUE, 0, TEST & !0x300e | 6 << 1);
        assert_eq!(draw::plans(&keep, SIZE, None, 128.0).count(), 1);
        assert!(refused(&keep, &light), "alpha test, AFAIL KEEP");
        // TFX decal on either layer.
        assert!(
            refused(&with(&base, |s| s.ctx.tex0 |= 1 << 35), &light),
            "decal base"
        );
        assert!(
            refused(&base, &with(&light, |s| s.ctx.tex0 |= 1 << 35)),
            "decal lightmap"
        );
        // No TCC on either layer.
        assert!(
            refused(&with(&base, |s| s.ctx.tex0 = 0), &light),
            "base without TCC"
        );
        assert!(
            refused(&base, &with(&light, |s| s.ctx.tex0 = 0)),
            "lightmap without TCC"
        );
        // A base draw of Cs·As (same pipeline as the opaque one).
        assert!(refused(&state(PRIM, 0x88, 0, TEST), &light), "base Cs·As");
        // A second pass of (0 - Cs)·As.
        assert!(
            refused(&base, &state(PRIM, 0x82, KEEP_ALPHA, TEST)),
            "(0 - Cs)·As"
        );
        // A lightmap pass that does not write depth.
        assert!(
            refused(&base, &with(&light, |s| s.ctx.zbuf = 1 << 32)),
            "lightmap ZMSK"
        );
        // A lightmap pass with another depth test than the base draw's.
        assert!(
            refused(
                &base,
                &with(&light, |s| s.ctx.test = TEST & !(3 << 17) | 1 << 17)
            ),
            "lightmap ZTST ALWAYS"
        );
    }

    /// A base batch (fans, strips) and its full re-draw (fans, strips), the
    /// frame edited by `edit` before the question is asked; the calls are 0..4.
    fn redraw_with(
        build: impl Fn(&mut Frame, u32, u32),
        edit: impl Fn(&mut GpuFrame),
    ) -> Option<Fused> {
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(fans(data));
        f.call(strips(0, 1, 0, data));
        let base = f.batch(0);
        let copy = f.data(VERTICES, 100);
        build(&mut f, data, copy);
        let light = f.batch(2);
        edit(&mut f.gpu);
        geometry(&f.gpu, &base, &light)
    }

    /// Where uniform qword `i` of call `call` is in `GpuFrame::calls`.
    fn uniform_at(g: &GpuFrame, call: usize, i: usize) -> usize {
        let base = g.call_start[1 + 5 * call + 3] as usize;
        if i >= GS_PARAMS {
            base + i - GS_PARAMS
        } else {
            base + 4 + i
        }
    }

    #[test]
    fn more_geometry_is_drawn_as_before() {
        let whole = |f: &mut Frame, _data: u32, copy: u32| {
            f.call(fans(copy));
            f.call(strips(0, 1, 0, copy));
        };
        assert!(redraw_with(whole, |_| {}).is_some());
        // The lightmap pass's strips with another guard scale, colour, XYOFFSET
        // or depth range, vertex register (st-uniforms-*, st-offset, st-misc).
        for (i, name) in [
            (uni::GUARD_SCALE, "guard scale"),
            (uni::GUARD_OFFSET, "guard offset"),
            (uni::COLOUR, "colour"),
            (gpu_params::OFFSET, "XYOFFSET"),
            (gpu_params::TEX, "texture scale"),
        ] {
            let edit = |g: &mut GpuFrame| {
                let at = uniform_at(g, 3, i);
                g.calls[at][0] ^= 1;
            };
            assert_eq!(redraw_with(whole, edit), None, "{name}");
        }
        let vreg = |g: &mut GpuFrame| {
            let at = uniform_at(g, 3, gpu_params::MISC);
            g.calls[at][3] = 4;
        };
        assert_eq!(redraw_with(whole, vreg), None, "vertex register");
        // The re-draw's fans: other triangles, another transform, other data,
        // none at all, another vertex count (fans-*).
        let fan_indices = |f: &mut Frame, _data: u32, copy: u32| {
            f.call(CallSpec {
                indices: vec![2, 4],
                ..fans(copy)
            });
            f.call(strips(0, 1, 0, copy));
        };
        assert_eq!(redraw_with(fan_indices, |_| {}), None, "fan triangles");
        let fan_scale = |f: &mut Frame, _data: u32, copy: u32| {
            f.call(CallSpec {
                scale: 2.0,
                ..fans(copy)
            });
            f.call(strips(0, 1, 0, copy));
        };
        assert_eq!(redraw_with(fan_scale, |_| {}), None, "fan transform");
        let fan_data = |f: &mut Frame, data: u32, copy: u32| {
            // (The fans from the base draw's data, the strips from the copy.)
            f.call(fans(data));
            f.call(CallSpec {
                info: [STRIPS, 0, VERTICES, 0],
                own_data: copy,
                ..strips(0, 0, copy, 0)
            });
        };
        assert_eq!(redraw_with(fan_data, |_| {}), None, "fan data");
        let no_fans = |f: &mut Frame, _data: u32, copy: u32| {
            f.call(strips(0, 0, copy, 0));
        };
        let no_light_fans = {
            let mut f = Frame::default();
            let data = f.data(VERTICES, 100);
            f.call(fans(data));
            f.call(strips(0, 1, 0, data));
            let base = f.batch(0);
            let copy = f.data(VERTICES, 100);
            no_fans(&mut f, data, copy);
            let light = f.batch(2);
            geometry(&f.gpu, &base, &light)
        };
        assert_eq!(no_light_fans, None, "no fans in the re-draw");
        let fan_count = |g: &mut GpuFrame| {
            for call in [0, 2] {
                let at = uniform_at(g, call, uni::INFO);
                g.calls[at][2] += 1;
            }
        };
        assert_eq!(redraw_with(whole, fan_count), None, "fan vertex count");
        // Another program's batches.
        let mut f = Frame::default();
        let data = f.data(VERTICES, 100);
        f.call(strips(0, 0, data, 0));
        let base = f.batch(0);
        let uv2 = f.data(VERTICES, 900);
        f.call(strips(1, 1, uv2, data));
        let light = f.batch(1);
        assert!(geometry(&f.gpu, &base, &light).is_some());
        let mesh = |b: &GpuBatch| GpuBatch {
            program: Program::Mat3Mesh,
            ..*b
        };
        assert_eq!(geometry(&f.gpu, &mesh(&base), &light), None, "program");
        assert_eq!(geometry(&f.gpu, &base, &mesh(&light)), None, "program");
        // An ST rewrite with another vertex count, or of a draw that is itself one.
        let count = |g: &mut GpuFrame| {
            let at = uniform_at(g, 1, uni::INFO);
            g.calls[at][2] += 1;
        };
        let mut g = f.gpu.clone();
        count(&mut g);
        assert_eq!(geometry(&g, &base, &light), None, "vertex count");
        let mut g = f.gpu.clone();
        let at = uniform_at(&g, 0, uni::INFO);
        g.calls[at][1] = 1;
        assert_eq!(geometry(&g, &base, &light), None, "base is a rewrite");
    }
}

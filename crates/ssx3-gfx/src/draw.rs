//! wgpu pipelines for GS draw states.
//!
//! GS blending is `(A − B) · C + D` (`docs/investigation/phase3-render.md`
//! §2.1), with A, B, D ∈ {Cs, Cd, 0} and C ∈ {As, Ad, FIX}. The coefficients
//! of Cs and Cd are each `α·C + β`. When C is known in the shader (As, FIX)
//! the source term is premultiplied there and the hardware adds the
//! destination term; with C = Ad both sides use the DstAlpha factor. Two
//! forms have no direct factor: `Cd·(1 + C)` (drawn as `C · Cd + Cd`, the
//! shader outputting C) and `Cs·(1 + C)` (premultiplied; the clamp matches
//! the GS's).

use ssx3_core::hash::HashMap;

mod driver_cache;
mod persist;

use crate::gs::DrawState;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Uniforms of one batch (`draw.wgsl` `Batch`), padded to 256 bytes.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct BatchU {
    pub size: [f32; 2],
    pub tfx: u32,
    pub flags: u32,
    pub atst: u32,
    pub aref: u32,
    pub side: u32,
    pub src_mode: u32,
    pub cs_a: f32,
    pub cs_b: f32,
    pub c_kind: u32,
    pub fix: f32,
    pub fogcol: [f32; 4],
    pub ta: [f32; 2],
    pub pad: [f32; 2],
}

/// Size of [`BatchU`] in bytes.
pub const BATCH_BYTES: u64 = 96;

pub const UNIFORM_STRIDE: u64 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PipeKey {
    pub blend: Option<(wgpu::BlendFactor, wgpu::BlendFactor, wgpu::BlendOperation)>,
    pub depth: wgpu::CompareFunction,
    pub depth_write: bool,
    pub write: u8, // ColorWrites bits
}

/// The batch state the fragment stage branches on (`KEYED` in draw.wgsl): a
/// keyed pipeline has it as constants, so its shader holds only the branches
/// its draws take. The values stay in the uniforms too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FragKey {
    flags: u32,
    tfx: u32,
    atst: u32,
    side: u32,
    src_mode: u32,
    c_kind: u32,
}

impl FragKey {
    /// `u`'s state as `shade` (draw.wgsl) reads it, with the flags of the
    /// lighting paths `lit` (gpuvu.wgsl `gpu_fragment`; 0 for the CPU-vertex
    /// stage). What the stage does not read is zero, so draws that differ
    /// only there share a pipeline.
    fn of(u: &BatchU, lit: u32) -> FragKey {
        const SHADE_FLAGS: u32 = 1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 256 | 512 | 2048 | 262144;
        const TEXTURED: u32 = 1;
        /// TCC, the texture alpha flags and the depth-indexed texel.
        const TEXTURED_ONLY: u32 = 2 | 16 | 32 | 256;
        const TEXTURE_ALPHA: u32 = 16;
        const TEXTURE_ALPHA_FIXED: u32 = 32;
        const DEST_ALPHA_TEST: u32 = 64;
        const DEST_ALPHA_PASS: u32 = 128;
        let lighting = LIT_FLAGS
            .iter()
            .filter(|&&(_, path)| lit & path != 0)
            .fold(0, |flags, &(flag, _)| flags | flag);
        let mut flags = u.flags & (SHADE_FLAGS | lighting);
        if flags & TEXTURED == 0 {
            flags &= !TEXTURED_ONLY;
        }
        if flags & TEXTURE_ALPHA == 0 {
            flags &= !TEXTURE_ALPHA_FIXED;
        }
        if flags & DEST_ALPHA_TEST == 0 {
            flags &= !DEST_ALPHA_PASS;
        }
        FragKey {
            flags,
            tfx: if flags & TEXTURED != 0 { u.tfx } else { 0 },
            atst: if u.side != 0 { u.atst } else { 0 },
            side: u.side,
            src_mode: u.src_mode,
            c_kind: u.c_kind,
        }
    }

    /// `u`'s state as the terrain layers' stage reads it: the glint flag only
    /// (gpuvu/terrain_layers.wgsl).
    fn layers(u: &BatchU) -> FragKey {
        const GLINTS: u32 = 2048;
        FragKey {
            flags: u.flags & GLINTS,
            ..Default::default()
        }
    }
}

/// The fragment stage's constants: with the lighting paths `lit` of a
/// GPU-vertex pipeline, and the key's of a keyed one.
fn fragment_constants(key: Option<FragKey>, lit: Option<u32>) -> Vec<(&'static str, f64)> {
    let mut c = Vec::new();
    if let Some(lit) = lit {
        c.push(("LIT", lit as f64));
    }
    if let Some(k) = key {
        c.extend([
            ("KEYED", 1.0),
            ("K_FLAGS", k.flags as f64),
            ("K_TFX", k.tfx as f64),
            ("K_ATST", k.atst as f64),
            ("K_SIDE", k.side as f64),
            ("K_SRC_MODE", k.src_mode as f64),
            ("K_C_KIND", k.c_kind as f64),
        ]);
    }
    c
}

/// What one draw of a batch needs: pipeline, uniforms, blend constant.
pub struct Plan {
    pub key: PipeKey,
    pub u: BatchU,
    pub constant: f64,
}

fn coef(a: u64, b: u64, d: u64, which: u64) -> (f32, f32) {
    let al = (a == which) as i32 - (b == which) as i32;
    (al as f32, (d == which) as u32 as f32)
}

/// Blend plan for ALPHA (with ABE) → (blend, src_mode, cs_a, cs_b, c_kind).
fn blend(
    alpha: u64,
) -> (
    Option<(wgpu::BlendFactor, wgpu::BlendFactor, wgpu::BlendOperation)>,
    u32,
    f32,
    f32,
    u32,
) {
    use wgpu::BlendFactor as F;
    use wgpu::BlendOperation as O;
    let (a, b, c, d) = (
        alpha & 3,
        (alpha >> 2) & 3,
        (alpha >> 4) & 3,
        (alpha >> 6) & 3,
    );
    let (sa, sb) = coef(a, b, d, 0);
    let (da, db) = coef(a, b, d, 1);
    if c == 1 {
        // C = Ad: factors from the stored destination alpha.
        let f = |al: f32, be: f32| match (al as i32, be as i32) {
            (0, 0) => (F::Zero, false),
            (0, 1) => (F::One, false),
            (1, 0) => (F::DstAlpha, false),
            (-1, 1) => (F::OneMinusDstAlpha, false),
            (-1, 0) => (F::DstAlpha, true),
            _ => (F::One, false),
        };
        let ((fs, ns), (fd, nd)) = (f(sa, sb), f(da, db));
        let op = match (ns, nd) {
            (true, false) => O::ReverseSubtract,
            (false, true) => O::Subtract,
            _ => O::Add,
        };
        return (Some((fs, fd, op)), 0, 0.0, 0.0, 1);
    }
    let c_kind = if c == 2 { 2 } else { 0 };
    let cf = if c == 2 { F::Constant } else { F::SrcAlpha };
    let cf1 = if c == 2 {
        F::OneMinusConstant
    } else {
        F::OneMinusSrcAlpha
    };
    let s_neg = sa < 0.0 && sb == 0.0;
    let (fd, d_neg) = match (da as i32, db as i32) {
        (0, 0) => (F::Zero, false),
        (0, 1) => (F::One, false),
        (1, 0) => (cf, false),
        (-1, 1) => (cf1, false),
        (-1, 0) => (cf, true),
        _ => {
            // Cd·(1 + C): only without a source term.
            if sa == 0.0 && sb == 0.0 {
                return (Some((F::Dst, F::One, O::Add)), 2, 0.0, 0.0, c_kind);
            }
            (F::One, false)
        }
    };
    let op = if s_neg {
        O::ReverseSubtract
    } else if d_neg {
        O::Subtract
    } else {
        O::Add
    };
    (Some((F::One, fd, op)), 1, sa, sb, c_kind)
}

fn compare(test: u64) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as C;
    if (test >> 16) & 1 == 0 {
        return C::Always;
    }
    match (test >> 17) & 3 {
        0 => C::Never,
        1 => C::Always,
        2 => C::GreaterEqual,
        _ => C::Greater,
    }
}

/// The draws for one batch: one, or two for an alpha test whose failing
/// pixels still write something (AFAIL ≠ KEEP); each split in two when FBA
/// is set and the blend reads the source alpha (the GS blends with As but
/// stores As | 0x80; the output alpha is both here).
/// `rt_psm`: the PSM of the render target the batch samples, if any.
///
/// `as_max`: the largest As the batch can produce. The shader's output is
/// clamped to 1.0 before blending, so a blend without a D term
/// ((A - B)·As) whose As can exceed 1.0 is drawn at half strength and then
/// doubled (Cd + Cd), the stored alpha separately.
/// (The terrain's lightmap pass, which is such a blend, is drawn with its
/// base layer instead where `layers::pairs` finds the two.)
pub fn plans(
    st: &DrawState,
    size: (u32, u32),
    rt_psm: Option<u32>,
    as_max: f32,
) -> impl Iterator<Item = Plan> + use<> {
    let alpha = st.ctx.alpha;
    let half =
        st.prim & (1 << 6) != 0 && (alpha >> 4) & 3 == 0 && (alpha >> 6) & 3 == 2 && as_max > 128.0;
    plans_unsplit(st, size, rt_psm)
        .into_iter()
        .flatten()
        .flat_map(move |p| split(p, half).into_iter().flatten())
}

/// The draws of one of a batch's unsplit draws ([`plans`]): `half` for a
/// blend drawn at half strength and doubled.
fn split(p: Plan, half: bool) -> [Option<Plan>; 3] {
    use wgpu::BlendFactor as F;
    let reads_as = |k: &PipeKey| {
        k.blend.is_some_and(|(s, d, _)| {
            [s, d]
                .iter()
                .any(|f| matches!(f, F::SrcAlpha | F::OneMinusSrcAlpha))
        })
    };
    if half && p.key.blend.is_some() && p.key.write & 7 != 0 {
        let last_z = p.key.depth_write;
        let alpha_too = p.key.write & 8 != 0;
        return [
            Some(Plan {
                key: PipeKey {
                    depth_write: false,
                    write: p.key.write & 7,
                    ..p.key
                },
                u: BatchU {
                    flags: (p.u.flags | 512) & !8,
                    ..p.u
                },
                constant: p.constant,
            }),
            Some(Plan {
                key: PipeKey {
                    blend: Some((F::Dst, F::One, wgpu::BlendOperation::Add)),
                    depth_write: last_z && !alpha_too,
                    write: p.key.write & 7,
                    ..p.key
                },
                u: BatchU {
                    flags: p.u.flags & !8,
                    src_mode: 2,
                    c_kind: 2,
                    fix: 1.0,
                    ..p.u
                },
                constant: p.constant,
            }),
            alpha_too.then_some(Plan {
                key: PipeKey {
                    blend: None,
                    write: 8,
                    ..p.key
                },
                u: p.u,
                constant: p.constant,
            }),
        ];
    }
    if p.u.flags & 8 == 0 || p.key.write & 8 == 0 || p.key.write & 7 == 0 || !reads_as(&p.key) {
        return [Some(p), None, None];
    }
    // Colour with the true As (no depth write, so the alpha draw still
    // passes the same depth test), then the stored alpha.
    [
        Some(Plan {
            key: PipeKey {
                depth_write: false,
                write: p.key.write & 7,
                ..p.key
            },
            u: BatchU {
                flags: p.u.flags & !8,
                ..p.u
            },
            constant: p.constant,
        }),
        Some(Plan {
            key: PipeKey {
                blend: None,
                write: 8,
                ..p.key
            },
            u: p.u,
            constant: p.constant,
        }),
        None,
    ]
}

/// A batch's draws before [`split`]: one, or two for an alpha test.
fn plans_unsplit(st: &DrawState, size: (u32, u32), rt_psm: Option<u32>) -> [Option<Plan>; 2] {
    let c = &st.ctx;
    let abe = st.prim & (1 << 6) != 0;
    let (bl, src_mode, cs_a, cs_b, c_kind) = if abe {
        blend(c.alpha)
    } else {
        (None, 0, 0.0, 0.0, 0)
    };
    let fix = ((c.alpha >> 32) & 0xff) as f64 / 128.0;
    let fbmsk = (c.frame >> 32) as u32;
    let mut write = 0xfu8;
    if fbmsk & 0xff00_0000 == 0xff00_0000 {
        write &= !8;
    }
    if fbmsk & 0x00ff_ffff == 0x00ff_ffff {
        write &= 8;
    }
    let zmsk = (c.zbuf >> 32) & 1 != 0;
    let depth = compare(c.test);
    let tex0 = c.tex0;
    let fogcol = [
        (st.fogcol & 0xff) as f32,
        ((st.fogcol >> 8) & 0xff) as f32,
        ((st.fogcol >> 16) & 0xff) as f32,
        0.0,
    ];
    let frame_src = (st.tex == Some(crate::gs::FRAME_TEX) || rt_psm.is_some()) as u32;
    let ct16 = rt_psm.is_some_and(|p| matches!(p, 2 | 10)) as u32;
    let flags = (st.prim >> 4 & 1)
        | (((tex0 >> 34) & 1) as u32) << 1
        | (st.prim >> 5 & 1) << 2
        | ((c.fba & 1) as u32) << 3
        | frame_src << 4
        | ct16 << 5;
    let u = BatchU {
        size: [size.0 as f32, size.1 as f32],
        tfx: ((tex0 >> 35) & 3) as u32,
        flags,
        atst: ((c.test >> 1) & 7) as u32,
        aref: ((c.test >> 4) & 0xff) as u32,
        side: 0,
        src_mode,
        cs_a,
        cs_b,
        c_kind,
        fix: fix as f32,
        fogcol,
        ta: [(st.texa & 0xff) as f32, ((st.texa >> 32) & 0xff) as f32],
        pad: [0.0; 2],
    };
    let base = PipeKey {
        blend: bl,
        depth,
        depth_write: !zmsk && depth != wgpu::CompareFunction::Never,
        write,
    };
    let ate = c.test & 1 != 0;
    let atst = (c.test >> 1) & 7;
    let afail = (c.test >> 12) & 3;
    if !ate || atst == 1 {
        return [
            Some(Plan {
                key: base,
                u,
                constant: fix,
            }),
            None,
        ];
    }
    let pass = Plan {
        key: base,
        u: BatchU { side: 1, ..u },
        constant: fix,
    };
    let fail = match afail {
        0 => None,
        1 => Some(PipeKey {
            depth_write: false,
            ..base
        }),
        2 => Some(PipeKey { write: 0, ..base }),
        _ => Some(PipeKey {
            depth_write: false,
            write: write & 7,
            ..base
        }),
    };
    [
        Some(pass),
        fail.map(|key| Plan {
            key,
            u: BatchU { side: 2, ..u },
            constant: fix,
        }),
    ]
}

/// The GPU-vertex shader module: the GS stages (draw.wgsl), the shared
/// vertex helpers (gpuvu.wgsl) and one file per program (`vs_<program>`).
const GPUVU_SOURCES: &[&str] = &[
    include_str!("draw.wgsl"),
    include_str!("gpuvu.wgsl"),
    include_str!("gpuvu/mat3.wgsl"),
    include_str!("gpuvu/mat3_strip.wgsl"),
    include_str!("gpuvu/mat6.wgsl"),
    include_str!("gpuvu/particles.wgsl"),
    include_str!("gpuvu/bezier.wgsl"),
];

/// The GPU-vertex module's shadow hook when it draws for the screen
/// (shadow.wgsl replaces it in the shadow pass).
/// Every lighting path at once (what a debug view compiles in).
pub(super) const ALL_LIT_PATHS: u32 = 63;

/// The renderer's lighting paths a GPU draw with batch flags `flags` can
/// take (`LIT` in gpuvu.wgsl): those of its flags; all of them with a debug
/// view on (`show`, `SSX3_SHADOW_SHOW`); none with the lighting off.
pub fn lit_paths(lighting: bool, show: f32, flags: u32) -> u32 {
    if !lighting {
        return 0;
    }
    if show != 0.0 {
        return ALL_LIT_PATHS;
    }
    LIT_FLAGS
        .iter()
        .filter(|(f, _)| flags & f != 0)
        .map(|(_, b)| b)
        .sum()
}

/// The batch flag of each lighting path and its `LIT` bit (gpuvu.wgsl
/// `gpu_fragment`).
const LIT_FLAGS: [(u32, u32); 5] = [(16384, 1), (4096, 2), (65536, 4), (131072, 8), (32768, 16)];

/// The module of the terrain's two layers in one draw (layers.rs): the
/// GPU-vertex module (with its clip-depth entry points if `clip_depth`) and
/// `gpuvu/terrain_layers.wgsl`, whose vertex entry point is wrapped the
/// same way (`gpuvu/terrain_layers_clip.wgsl`).
fn layers_source(clip_depth: bool) -> String {
    const ENTRY: &str = "@vertex\nfn vs_terrain_layers(@builtin(vertex_index) k: u32, @builtin(instance_index) inst: u32)";
    let layers = LAYERS_SOURCES[0].replace("\r\n", "\n");
    if !clip_depth {
        return GPUVU_SOURCES.join("\n") + "\n" + NO_SHADOW + &layers;
    }
    assert_eq!(
        layers.matches(ENTRY).count(),
        1,
        "terrain layers entry point"
    );
    clip_depth_source()
        + "\n"
        + &layers.replace(ENTRY, "fn vsb_terrain_layers(k: u32, inst: u32)")
        + "\n"
        + LAYERS_SOURCES[1]
}

/// `gpuvu/terrain_layers.wgsl` and its clip-depth vertex entry point.
const LAYERS_SOURCES: [&str; 2] = [
    include_str!("gpuvu/terrain_layers.wgsl"),
    include_str!("gpuvu/terrain_layers_clip.wgsl"),
];

/// The GPU-vertex module with the clip-depth entry points
/// (`gpuvu/clip_depth.wgsl`): the programs' entry points become functions
/// (`vsb_*`) that new entry points of the same names wrap.
fn clip_depth_source() -> String {
    const ENTRY: &str = "@vertex\nfn vs_";
    const ARGS: &str =
        "(@builtin(vertex_index) k: u32, @builtin(instance_index) inst: u32) -> VOut";
    // A CRLF checkout (git on Windows) embeds `\r\n`: the entry-point
    // patterns below match `\n` only.
    let body = (GPUVU_SOURCES.join("\n") + "\n" + NO_SHADOW).replace("\r\n", "\n");
    assert_eq!(body.matches(ENTRY).count(), 8, "gpuvu entry points");
    "enable clip_distances;\n".to_string()
        + &body
            .replace(ENTRY, "fn vsb_")
            .replace(ARGS, "(k: u32, inst: u32) -> VOut")
        + "\n"
        + include_str!("gpuvu/clip_depth.wgsl")
}

const NO_SHADOW: &str = "const SHADOW_PASS: bool = false;\nfn shadow_out(o: VOut, hc: vec4<f32>) -> VOut { return o; }\n";

/// The shadow pass's depth format.
pub const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The shadow pass's largest depth bias: about 10 world units of the
/// light's depth range (`shadow::light`: 1.5 × the shadow range).
const SHADOW_BIAS_CLAMP: f32 = 10.0 / 36000.0;

pub struct Pipelines {
    module: wgpu::ShaderModule,
    pub layout: wgpu::BindGroupLayout,
    pl: wgpu::PipelineLayout,
    cache: HashMap<(PipeKey, Option<FragKey>), wgpu::RenderPipeline>,
    /// GPU-computed vertices (gpuvu.wgsl after draw.wgsl): bind group 1
    /// holds the calls' uniforms and inputs.
    gpu_module: wgpu::ShaderModule,
    /// `gpu_module` takes the GS depth from the vertices (`clip_depth_source`).
    clip_depth: bool,
    pub gpu_layout: wgpu::BindGroupLayout,
    gpu_pl: wgpu::PipelineLayout,
    /// (Keyed also by the lighting paths compiled in: [`lit_paths`].)
    gpu_cache:
        HashMap<(PipeKey, ssx3_render::gpu::Program, u32, Option<FragKey>), wgpu::RenderPipeline>,
    prewarm_rx: Option<std::sync::mpsc::Receiver<(Prewarm, wgpu::RenderPipeline)>>,
    /// Sent to the prewarm thread and not back yet.
    prewarming: ssx3_core::hash::HashSet<Prewarm>,
    /// Prewarmed pipelines whose keys no draw has asked for since a renderer
    /// change, until one does ([`Pipelines::claim`]): that is what keeps a
    /// key in the file, so one this renderer never draws with leaves it.
    carried: HashMap<Prewarm, wgpu::RenderPipeline>,
    /// Keyed pipelines a draw needed before they were made ([`Pipelines::keyed_ready`]).
    keyed: Option<Keyed>,
    /// Starts of that thread left: each one, failed or not, spends one; a
    /// thread that died is started again while any are left.
    keyed_starts: u8,
    key_store: Option<persist::KeyStore>,
    /// Setup with the saved files in progress: until prewarm ends.
    start: Option<persist::StartMark>,
    driver_cache: Option<driver_cache::DriverCache>,
    /// The shadow pass (shadow.wgsl; bind group 1 with a placeholder map).
    shadow_module: wgpu::ShaderModule,
    shadow_pl: wgpu::PipelineLayout,
    shadow_cache: HashMap<ssx3_render::gpu::Program, wgpu::RenderPipeline>,
    /// The world's casters (shadow.wgsl `vs_caster`).
    pub caster: wgpu::RenderPipeline,
    /// Their alpha cut-outs (`vs_caster_cut`; group 2: texture, sampler).
    pub caster_cut: wgpu::RenderPipeline,
    pub cut_layout: wgpu::BindGroupLayout,
    /// The terrain's two layers in one draw (layers.rs; group 2: the
    /// lightmap and its sampler, laid out as the cut-outs').
    layers_module: wgpu::ShaderModule,
    layers_pl: wgpu::PipelineLayout,
    layers_cache: HashMap<(PipeKey, Option<FragKey>), wgpu::RenderPipeline>,
}

impl Pipelines {
    /// Pipelines created on demand, nothing kept between runs.
    pub fn new(dev: &wgpu::Device) -> Pipelines {
        Self::build(dev, None)
    }

    /// Also records the pipelines this run needs and keeps them for the next.
    pub fn with_saved(dev: &wgpu::Device, adapter: &wgpu::AdapterInfo) -> Pipelines {
        let writer = persist::Writer::start().map(std::sync::Arc::new);
        Self::build(dev, writer.map(|w| (w, adapter)))
    }

    fn build(
        dev: &wgpu::Device,
        saved: Option<(std::sync::Arc<persist::Writer>, &wgpu::AdapterInfo)>,
    ) -> Pipelines {
        let (writer, adapter) = saved.unzip();
        // Before anything is made from the saved files: a start that died
        // during setup leaves its marker, and the next begins without them.
        let start = writer.as_ref().and_then(|_| persist::start());
        let fresh = start.as_ref().is_some_and(|&(_, unfinished)| unfinished);
        let driver_cache = writer
            .clone()
            .zip(adapter)
            .and_then(|(w, a)| driver_cache::DriverCache::open(dev, a, w, fresh));
        let module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssx3-gfx draw.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("draw.wgsl").into()),
        });
        let layout = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssx3-gfx"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(BATCH_BYTES),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // The depth buffer as drawn before this batch (depth fog).
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The frame as drawn before this batch (destination alpha
                // test).
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssx3-gfx"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // The GS depth from the vertices where the device can clip by
        // distance with unclipped depth (`SSX3_CLIP_DEPTH=0`: from the
        // fragments, as before; exact to the GS's per-pixel depth rules).
        let clip_depth = dev
            .features()
            .contains(wgpu::Features::DEPTH_CLIP_CONTROL | wgpu::Features::CLIP_DISTANCES)
            && ssx3_core::config::var("SSX3_CLIP_DEPTH").is_none_or(|v| v != "0");
        let gpu_module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssx3-gfx gpuvu.wgsl"),
            source: wgpu::ShaderSource::Wgsl(if clip_depth {
                clip_depth_source().into()
            } else {
                (GPUVU_SOURCES.join("\n") + "\n" + NO_SHADOW).into()
            }),
        });
        let shadow_module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssx3-gfx shadow.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                (GPUVU_SOURCES.join("\n") + "\n" + include_str!("shadow.wgsl")).into(),
            ),
        });
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        // 5..7: sun shadows (shadow.rs): uniforms, the map, its sampler.
        let shadow_entries = [
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
        ];
        let gpu_layout = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssx3-gfx gpuvu"),
            entries: &[
                storage(0),
                storage(1),
                storage(2),
                storage(3),
                storage(4),
                shadow_entries[0],
                shadow_entries[1],
                shadow_entries[2],
            ],
        });
        let gpu_pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssx3-gfx gpuvu"),
            bind_group_layouts: &[Some(&layout), Some(&gpu_layout)],
            immediate_size: 0,
        });
        let shadow_pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssx3-gfx shadow"),
            bind_group_layouts: &[Some(&layout), Some(&gpu_layout)],
            immediate_size: 0,
        });
        let caster = dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ssx3-gfx world casters"),
            layout: Some(&shadow_pl),
            vertex: wgpu::VertexState {
                module: &shadow_module,
                entry_point: Some("vs_caster"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SHADOW_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 1.5,
                    // (At most ~10 world units: triangles edge-on to the
                    // sun (a rider's sides) were pushed past the snow.)
                    clamp: SHADOW_BIAS_CLAMP,
                },
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: driver_cache.as_ref().map(|d| &d.cache),
        });
        let cut_layout = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssx3-gfx cut-out"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let cut_pl = dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssx3-gfx cut-out"),
            bind_group_layouts: &[Some(&layout), Some(&gpu_layout), Some(&cut_layout)],
            immediate_size: 0,
        });
        let caster_cut = dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ssx3-gfx world cut-outs"),
            layout: Some(&cut_pl),
            vertex: wgpu::VertexState {
                module: &shadow_module,
                entry_point: Some("vs_caster_cut"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 20,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: SHADOW_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 1.5,
                    // (At most ~10 world units: triangles edge-on to the
                    // sun (a rider's sides) were pushed past the snow.)
                    clamp: SHADOW_BIAS_CLAMP,
                },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shadow_module,
                entry_point: Some("fs_caster_cut"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: driver_cache.as_ref().map(|d| &d.cache),
        });
        let layers_module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssx3-gfx terrain_layers.wgsl"),
            source: wgpu::ShaderSource::Wgsl(layers_source(clip_depth).into()),
        });
        Pipelines {
            layers_module,
            layers_pl: cut_pl,
            layers_cache: HashMap::default(),
            caster,
            caster_cut,
            cut_layout,
            module,
            layout,
            pl,
            cache: HashMap::default(),
            gpu_module,
            clip_depth,
            gpu_layout,
            gpu_pl,
            gpu_cache: HashMap::default(),
            prewarm_rx: None,
            prewarming: Default::default(),
            carried: HashMap::default(),
            keyed: None,
            keyed_starts: KEYED_STARTS,
            key_store: writer.and_then(|w| persist::KeyStore::open(w, fresh)),
            driver_cache,
            start: start.map(|(mark, _)| mark),
            shadow_module,
            shadow_pl,
            shadow_cache: HashMap::default(),
        }
    }

    /// Compile descriptors recorded on earlier runs, on a background worker
    /// while boot proceeds. Draws still create a pipeline on demand if the
    /// worker has not finished it. Keyed ones too, after the generic ones (a
    /// draw takes the generic pipeline until its keyed one is made), unless
    /// `SSX3_GFX_KEYED=0`.
    ///
    /// The keys of a stale file (another renderer's) are the exception: the
    /// generic ones, and each keyed variant's generic fallback, compile
    /// synchronously during setup, and only the variants use the worker.
    /// What is made from them waits in `carried` for a draw to ask for it.
    pub fn prewarm_recorded(&mut self, dev: &wgpu::Device) {
        // Setup ends here with nothing to prewarm, else when the worker does.
        let mark = self.start.take();
        let no_keyed = crate::debug::get().no_keyed;
        let (keys, stale) = self
            .key_store
            .as_ref()
            .map_or_else(Default::default, |s| (s.keys(), s.stale()));
        let mut keys: Vec<Prewarm> = keys
            .into_iter()
            .filter(|k| !no_keyed || k.frag_key().is_none())
            .collect();
        keys.sort_by_key(|k| k.frag_key().is_some());
        if keys.is_empty() {
            return;
        }
        let maker = self.maker(dev);
        if stale {
            // Compile the generic set now, during setup, instead of racing
            // the first ride frames on the render thread. Keyed variants
            // keep their generic fallback and compile on the background
            // thread (below), as on a miss.
            let (mut generic, keyed): (Vec<Prewarm>, Vec<Prewarm>) =
                keys.into_iter().partition(|k| k.frag_key().is_none());
            // Each keyed variant's generic fallback is compiled here too.
            for key in keyed.iter().map(|k| k.generic()) {
                if !generic.contains(&key) {
                    generic.push(key);
                }
            }
            for key in generic {
                let pipe = maker.make(key);
                self.carried.insert(key, pipe);
            }
            if let Some(store) = &mut self.driver_cache {
                store.mark_dirty();
            }
            if keyed.is_empty() {
                return;
            }
            keys = keyed;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.prewarm_rx = Some(rx);
        self.prewarming = keys.iter().copied().collect();
        // If the thread cannot start, draws create their pipelines on demand.
        let spawned = std::thread::Builder::new()
            .name("pipeline-prewarm".into())
            .spawn(move || {
                let _mark = mark;
                for key in keys {
                    if tx.send((key, maker.make(key))).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            self.prewarm_rx = None;
            self.prewarming.clear();
        }
    }

    /// What another thread needs to make any of these pipelines.
    fn maker(&self, dev: &wgpu::Device) -> Maker {
        Maker {
            dev: dev.clone(),
            module: self.module.clone(),
            pl: self.pl.clone(),
            gpu_module: self.gpu_module.clone(),
            gpu_pl: self.gpu_pl.clone(),
            clip_depth: self.clip_depth,
            shadow_module: self.shadow_module.clone(),
            shadow_pl: self.shadow_pl.clone(),
            layers_module: self.layers_module.clone(),
            layers_pl: self.layers_pl.clone(),
            driver_cache: self.driver_cache.as_ref().map(|d| d.cache.clone()),
        }
    }

    fn has(&self, key: Prewarm) -> bool {
        match key {
            Prewarm::Gpu(k, p, lit, fk) => self.gpu_cache.contains_key(&(k, p, lit, fk)),
            Prewarm::Cpu(k, fk) => self.cache.contains_key(&(k, fk)),
            Prewarm::Shadow(p) => self.shadow_cache.contains_key(&p),
            Prewarm::Layers(k, fk) => self.layers_cache.contains_key(&(k, fk)),
        }
    }

    /// (A draw that raced a worker made its own: keep that one.)
    fn insert(&mut self, key: Prewarm, pipe: wgpu::RenderPipeline) {
        match key {
            Prewarm::Gpu(k, p, lit, fk) => {
                self.gpu_cache.entry((k, p, lit, fk)).or_insert(pipe);
            }
            Prewarm::Cpu(k, fk) => {
                self.cache.entry((k, fk)).or_insert(pipe);
            }
            Prewarm::Shadow(p) => {
                self.shadow_cache.entry(p).or_insert(pipe);
            }
            Prewarm::Layers(k, fk) => {
                self.layers_cache.entry((k, fk)).or_insert(pipe);
            }
        }
    }

    /// A draw's first use of a pipeline that waited in `carried`: moves it
    /// to its cache and records that its key was asked for.
    fn claim(&mut self, key: Prewarm) -> bool {
        let Some(pipe) = self.carried.remove(&key) else {
            return false;
        };
        self.insert(key, pipe);
        if let Some(store) = &mut self.key_store {
            store.record(key);
        }
        true
    }

    /// Whether keyed pipeline `key` can draw now. If not, it is made on a
    /// thread of its own (the render thread never waits for a keyed
    /// compile) and recorded for the next start: its draws take the generic
    /// pipeline until it arrives.
    fn keyed_ready(&mut self, dev: &wgpu::Device, key: Prewarm) -> bool {
        if self.has(key) {
            return true;
        }
        self.drain_prewarm();
        self.drain_keyed();
        if self.has(key) || self.claim(key) {
            return true;
        }
        if self.prewarming.contains(&key) {
            return false;
        }
        if self.keyed.is_none() && self.keyed_starts > 0 {
            self.keyed_starts -= 1;
            self.keyed = Keyed::start(self.maker(dev));
        }
        let Some(keyed) = &mut self.keyed else {
            return false;
        };
        if keyed.pending.contains(&key) {
            return false;
        }
        if keyed.tx.send(key).is_err() {
            // The thread has died: a later miss starts another.
            self.keyed = None;
            return false;
        }
        keyed.pending.insert(key);
        self.note_new(key);
        false
    }

    fn drain_keyed(&mut self) {
        let Some(keyed) = &mut self.keyed else { return };
        let mut made = Vec::new();
        let died = loop {
            match keyed.rx.try_recv() {
                Ok(m) => made.push(m),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        for (key, _) in &made {
            keyed.pending.remove(key);
        }
        if died {
            // A later miss starts another; what it was making is asked again.
            self.keyed = None;
        }
        for (key, pipe) in made {
            self.insert(key, pipe);
            if let Some(store) = &mut self.driver_cache {
                store.mark_dirty();
            }
        }
    }

    /// A pipeline the worker had not finished: record it for the next start,
    /// and note that the driver may have compiled something worth keeping.
    /// (One waiting in `carried` is there already: [`Pipelines::claim`].)
    fn note_new(&mut self, key: Prewarm) {
        if self.claim(key) {
            return;
        }
        if let Some(store) = &mut self.key_store {
            store.record(key);
        }
        if let Some(store) = &mut self.driver_cache {
            store.mark_dirty();
        }
    }

    fn drain_prewarm(&mut self) {
        loop {
            let Some(rx) = &self.prewarm_rx else { return };
            match rx.try_recv() {
                Ok((key, pipe)) => {
                    self.prewarming.remove(&key);
                    let store = self.key_store.as_ref();
                    if store.is_some_and(|s| s.unasked(key)) {
                        self.carried.insert(key, pipe);
                    } else {
                        self.insert(key, pipe);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_rx = None;
                    self.prewarming.clear();
                    // A driver update empties the loaded cache: the writer
                    // compares what prewarm built with what is on disk.
                    if let Some(store) = &mut self.driver_cache {
                        store.mark_dirty();
                    }
                    return;
                }
            }
        }
    }

    /// A shadow pipeline made earlier with [`Pipelines::shadow`].
    pub fn cached_shadow(&self, p: ssx3_render::gpu::Program) -> &wgpu::RenderPipeline {
        &self.shadow_cache[&p]
    }

    /// The shadow pass's pipeline for program `p` (depth only, nearest
    /// wins; a slope-scaled bias against self-shadowing).
    pub fn shadow(
        &mut self,
        dev: &wgpu::Device,
        p: ssx3_render::gpu::Program,
    ) -> &wgpu::RenderPipeline {
        if !self.shadow_cache.contains_key(&p) {
            self.drain_prewarm();
        }
        if !self.shadow_cache.contains_key(&p) {
            self.note_new(Prewarm::Shadow(p));
        }
        let (module, pl) = (&self.shadow_module, &self.shadow_pl);
        let driver = self.driver_cache.as_ref().map(|d| &d.cache);
        self.shadow_cache
            .entry(p)
            .or_insert_with(|| shadow_pipeline(dev, module, pl, p, driver))
    }

    /// A GPU-vertex pipeline made earlier with [`Pipelines::get_gpu`].
    pub fn cached_gpu(
        &self,
        k: PipeKey,
        p: ssx3_render::gpu::Program,
        lit: u32,
        fk: Option<FragKey>,
    ) -> &wgpu::RenderPipeline {
        &self.gpu_cache[&(k, p, lit, fk)]
    }

    /// Makes the pipeline for `k` with the vertices of program `p` computed
    /// on the GPU (`vs_<program>`, no vertex buffer), and with uniforms `u`
    /// the one keyed with their [`FragKey`] once it is ready: the key to draw
    /// with ([`Pipelines::keyed_ready`]).
    pub fn get_gpu(
        &mut self,
        dev: &wgpu::Device,
        k: PipeKey,
        p: ssx3_render::gpu::Program,
        lit: u32,
        u: Option<&BatchU>,
    ) -> Option<FragKey> {
        let keyed = u.map(|u| Prewarm::Gpu(k, p, lit, Some(FragKey::of(u, lit))));
        if keyed.is_some_and(|key| self.has(key)) {
            return keyed.and_then(Prewarm::frag_key);
        }
        if !self.gpu_cache.contains_key(&(k, p, lit, None)) {
            self.drain_prewarm();
        }
        if !self.gpu_cache.contains_key(&(k, p, lit, None)) {
            self.note_new(Prewarm::Gpu(k, p, lit, None));
        }
        let (module, pl, clip_depth) = (&self.gpu_module, &self.gpu_pl, self.clip_depth);
        let driver = self.driver_cache.as_ref().map(|d| &d.cache);
        self.gpu_cache
            .entry((k, p, lit, None))
            .or_insert_with(|| gpu_pipeline(dev, module, pl, clip_depth, k, p, lit, None, driver));
        self.keyed(dev, keyed)
    }

    /// `key`'s fragment key if that keyed pipeline can draw now
    /// ([`Pipelines::keyed_ready`]).
    fn keyed(&mut self, dev: &wgpu::Device, key: Option<Prewarm>) -> Option<FragKey> {
        key.filter(|&key| self.keyed_ready(dev, key))
            .and_then(Prewarm::frag_key)
    }

    /// A pipeline made earlier with [`Pipelines::get_layers`].
    pub fn cached_layers(&self, k: PipeKey, fk: Option<FragKey>) -> &wgpu::RenderPipeline {
        &self.layers_cache[&(k, fk)]
    }

    /// Makes the pipeline for `k` of the terrain's two layers in one draw
    /// (layers.rs): the key to draw with, as [`Pipelines::get_gpu`].
    pub fn get_layers(
        &mut self,
        dev: &wgpu::Device,
        k: PipeKey,
        u: Option<&BatchU>,
    ) -> Option<FragKey> {
        let keyed = u.map(|u| Prewarm::Layers(k, Some(FragKey::layers(u))));
        if keyed.is_some_and(|key| self.has(key)) {
            return keyed.and_then(Prewarm::frag_key);
        }
        if !self.layers_cache.contains_key(&(k, None)) {
            self.drain_prewarm();
        }
        if !self.layers_cache.contains_key(&(k, None)) {
            self.note_new(Prewarm::Layers(k, None));
        }
        let (module, pl, clip_depth) = (&self.layers_module, &self.layers_pl, self.clip_depth);
        let driver = self.driver_cache.as_ref().map(|d| &d.cache);
        self.layers_cache
            .entry((k, None))
            .or_insert_with(|| layers_pipeline(dev, module, pl, clip_depth, k, None, driver));
        self.keyed(dev, keyed)
    }

    /// A pipeline made earlier with [`Pipelines::get`].
    pub fn cached(&self, k: PipeKey, fk: Option<FragKey>) -> &wgpu::RenderPipeline {
        &self.cache[&(k, fk)]
    }

    /// Makes the pipeline for `k`: the key to draw with, as
    /// [`Pipelines::get_gpu`].
    pub fn get(&mut self, dev: &wgpu::Device, k: PipeKey, u: Option<&BatchU>) -> Option<FragKey> {
        let keyed = u.map(|u| Prewarm::Cpu(k, Some(FragKey::of(u, 0))));
        if keyed.is_some_and(|key| self.has(key)) {
            return keyed.and_then(Prewarm::frag_key);
        }
        if !self.cache.contains_key(&(k, None)) {
            self.drain_prewarm();
        }
        if !self.cache.contains_key(&(k, None)) {
            self.note_new(Prewarm::Cpu(k, None));
        }
        let (module, pl) = (&self.module, &self.pl);
        let driver = self.driver_cache.as_ref().map(|d| &d.cache);
        self.cache
            .entry((k, None))
            .or_insert_with(|| cpu_pipeline(dev, module, pl, k, None, driver));
        self.keyed(dev, keyed)
    }

    /// Once a frame: takes in what prewarm has finished and has the writer
    /// thread save what was recorded, when due.
    pub fn flush_due(&mut self) {
        self.drain_prewarm();
        self.drain_keyed();
        if let Some(store) = &mut self.key_store {
            store.flush_due();
        }
        if let Some(store) = &mut self.driver_cache {
            store.flush_due();
        }
    }
}

/// A pipeline recorded for the next start: its kind and key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Prewarm {
    Gpu(PipeKey, ssx3_render::gpu::Program, u32, Option<FragKey>),
    Cpu(PipeKey, Option<FragKey>),
    Shadow(ssx3_render::gpu::Program),
    Layers(PipeKey, Option<FragKey>),
}

impl Prewarm {
    fn frag_key(self) -> Option<FragKey> {
        match self {
            Prewarm::Gpu(.., fk) | Prewarm::Cpu(_, fk) | Prewarm::Layers(_, fk) => fk,
            Prewarm::Shadow(_) => None,
        }
    }

    /// The same pipeline without its fragment key: the fallback a keyed
    /// draw uses until its variant is ready.
    fn generic(self) -> Prewarm {
        match self {
            Prewarm::Gpu(k, p, lit, _) => Prewarm::Gpu(k, p, lit, None),
            Prewarm::Cpu(k, _) => Prewarm::Cpu(k, None),
            Prewarm::Layers(k, _) => Prewarm::Layers(k, None),
            Prewarm::Shadow(p) => Prewarm::Shadow(p),
        }
    }
}

/// What a thread other than the render thread needs to make a pipeline.
struct Maker {
    dev: wgpu::Device,
    module: wgpu::ShaderModule,
    pl: wgpu::PipelineLayout,
    gpu_module: wgpu::ShaderModule,
    gpu_pl: wgpu::PipelineLayout,
    clip_depth: bool,
    shadow_module: wgpu::ShaderModule,
    shadow_pl: wgpu::PipelineLayout,
    layers_module: wgpu::ShaderModule,
    layers_pl: wgpu::PipelineLayout,
    driver_cache: Option<wgpu::PipelineCache>,
}

impl Maker {
    fn make(&self, key: Prewarm) -> wgpu::RenderPipeline {
        let (dev, cache) = (&self.dev, self.driver_cache.as_ref());
        match key {
            Prewarm::Gpu(k, p, lit, fk) => gpu_pipeline(
                dev,
                &self.gpu_module,
                &self.gpu_pl,
                self.clip_depth,
                k,
                p,
                lit,
                fk,
                cache,
            ),
            Prewarm::Cpu(k, fk) => cpu_pipeline(dev, &self.module, &self.pl, k, fk, cache),
            Prewarm::Shadow(p) => {
                shadow_pipeline(dev, &self.shadow_module, &self.shadow_pl, p, cache)
            }
            Prewarm::Layers(k, fk) => layers_pipeline(
                dev,
                &self.layers_module,
                &self.layers_pl,
                self.clip_depth,
                k,
                fk,
                cache,
            ),
        }
    }
}

/// The thread that makes keyed pipelines draws needed before prewarm had
/// them, one at a time, in the order asked.
struct Keyed {
    tx: std::sync::mpsc::Sender<Prewarm>,
    rx: std::sync::mpsc::Receiver<(Prewarm, wgpu::RenderPipeline)>,
    /// Asked for and not back yet.
    pending: ssx3_core::hash::HashSet<Prewarm>,
}

/// How often [`Keyed`] may be started in a run: after that, keyed draws
/// that missed stay generic.
const KEYED_STARTS: u8 = 3;

impl Keyed {
    /// `None` if the thread cannot start.
    fn start(maker: Maker) -> Option<Keyed> {
        let (tx, jobs) = std::sync::mpsc::channel::<Prewarm>();
        let (done, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("pipeline-keyed".into())
            .spawn(move || {
                for key in jobs {
                    if done.send((key, maker.make(key))).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Keyed {
            tx,
            rx,
            pending: Default::default(),
        })
    }
}

/// The pipeline of the terrain's two layers in one draw
/// ([`Pipelines::get_layers`]).
fn layers_pipeline(
    dev: &wgpu::Device,
    module: &wgpu::ShaderModule,
    pl: &wgpu::PipelineLayout,
    clip_depth: bool,
    k: PipeKey,
    fk: Option<FragKey>,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let blend = k.blend.map(|(s, d, op)| wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: s,
            dst_factor: d,
            operation: op,
        },
        alpha: wgpu::BlendComponent::REPLACE,
    });
    let constants = fragment_constants(fk, None);
    dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ssx3-gfx terrain layers"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_terrain_layers"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            unclipped_depth: clip_depth,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(k.depth_write),
            depth_compare: Some(k.depth),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(if clip_depth {
                "fs_terrain_layers_nd"
            } else {
                "fs_terrain_layers"
            }),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::from_bits_truncate(k.write as u32),
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

/// The shadow-map pipeline ([`Pipelines::shadow`]).
fn shadow_pipeline(
    dev: &wgpu::Device,
    module: &wgpu::ShaderModule,
    pl: &wgpu::PipelineLayout,
    p: ssx3_render::gpu::Program,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ssx3-gfx shadow"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(p.vs_entry()),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.5,
                clamp: SHADOW_BIAS_CLAMP,
            },
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_shadow"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache,
    })
}

/// The GPU-vertex draw pipeline ([`Pipelines::get_gpu`]).
#[allow(clippy::too_many_arguments)]
fn gpu_pipeline(
    dev: &wgpu::Device,
    module: &wgpu::ShaderModule,
    pl: &wgpu::PipelineLayout,
    clip_depth: bool,
    k: PipeKey,
    p: ssx3_render::gpu::Program,
    lit: u32,
    fk: Option<FragKey>,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let entry = p.vs_entry();
    let constants = fragment_constants(fk, Some(lit));
    let blend = k.blend.map(|(s, d, op)| wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: s,
            dst_factor: d,
            operation: op,
        },
        alpha: wgpu::BlendComponent::REPLACE,
    });
    dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ssx3-gfx gpuvu draw"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            unclipped_depth: clip_depth,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(k.depth_write),
            depth_compare: Some(k.depth),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(if clip_depth { "fs_gpu_nd" } else { "fs_gpu" }),
            // The lighting paths the draw can take; the others are
            // compiled out (`LIT`, gpuvu.wgsl). A keyed pipeline: its
            // batch state too (`KEYED`, draw.wgsl).
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::from_bits_truncate(k.write as u32),
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

/// The CPU-vertex draw pipeline ([`Pipelines::get`]).
fn cpu_pipeline(
    dev: &wgpu::Device,
    module: &wgpu::ShaderModule,
    pl: &wgpu::PipelineLayout,
    k: PipeKey,
    fk: Option<FragKey>,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let constants = fragment_constants(fk, None);
    let attrs =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x4, 3 => Float32x4];
    let blend = k.blend.map(|(s, d, op)| wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: s,
            dst_factor: d,
            operation: op,
        },
        alpha: wgpu::BlendComponent::REPLACE,
    });
    dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ssx3-gfx draw"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<crate::gs::Vtx>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attrs,
            })],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(k.depth_write),
            depth_compare: Some(k.depth),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format: COLOR_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::from_bits_truncate(k.write as u32),
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

/// Sampler description from CLAMP and TEX1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SampKey {
    pub linear: bool,
    pub wrap_s: bool,
    pub wrap_t: bool,
}

pub fn samp_key(st: &DrawState) -> SampKey {
    let c = &st.ctx;
    SampKey {
        linear: (c.tex1 >> 5) & 1 != 0,
        wrap_s: c.clamp & 3 == 0,
        wrap_t: (c.clamp >> 2) & 3 == 0,
    }
}

/// `aniso`: the anisotropic filtering level (1 = off, up to 16) for linear
/// samplers.
pub fn sampler(dev: &wgpu::Device, k: SampKey, aniso: u16) -> wgpu::Sampler {
    let mode = |w: bool| {
        if w {
            wgpu::AddressMode::Repeat
        } else {
            wgpu::AddressMode::ClampToEdge
        }
    };
    let f = if k.linear {
        wgpu::FilterMode::Linear
    } else {
        wgpu::FilterMode::Nearest
    };
    dev.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("ssx3-gfx"),
        address_mode_u: mode(k.wrap_s),
        address_mode_v: mode(k.wrap_t),
        mag_filter: f,
        min_filter: f,
        // (Only replacement textures have mip levels; anisotropic filtering
        // keeps their detail on surfaces seen at a glancing angle.)
        mipmap_filter: if k.linear {
            wgpu::MipmapFilterMode::Linear
        } else {
            wgpu::MipmapFilterMode::Nearest
        },
        anisotropy_clamp: if k.linear { aniso.clamp(1, 16) } else { 1 },
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gs::{Ctx, DrawState};

    /// A textured, blended triangle with ALPHA = (Cs - Cd)·As + Cd.
    fn blended(fba: u64, fbmsk: u32) -> DrawState {
        DrawState {
            prim: (1 << 4) | (1 << 6),
            ctx: Ctx {
                alpha: 0x44,
                fba,
                frame: (fbmsk as u64) << 32,
                test: 0x5_0000,
                zbuf: 0,
                ..Default::default()
            },
            texa: 0,
            fogcol: 0,
            tex: None,
            target: 0,
        }
    }

    #[test]
    fn blend_reads_source_alpha() {
        let p: Vec<Plan> = plans(&blended(0, 0), (512, 448), None, 128.0).collect();
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].key.blend,
            Some((
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrcAlpha,
                wgpu::BlendOperation::Add
            ))
        );
        assert_eq!(p[0].u.src_mode, 1);
    }

    #[test]
    fn fba_does_not_change_the_blend_factor() {
        // The GS blends with As and stores As | 0x80: colour with the true
        // As first (FBA off, no depth write), then the stored alpha alone.
        let p: Vec<Plan> = plans(&blended(1, 0), (512, 448), None, 128.0).collect();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].key.write, 7);
        assert_eq!(p[0].u.flags & 8, 0);
        assert!(!p[0].key.depth_write);
        assert!(p[0].key.blend.is_some());
        assert_eq!(p[1].key.write, 8);
        assert_eq!(p[1].u.flags & 8, 8);
        assert!(p[1].key.blend.is_none());
        assert!(p[1].key.depth_write);
    }

    #[test]
    fn source_alpha_over_one_without_d_is_halved_then_doubled() {
        // (Cd - Cs)·As (lightmaps) with As up to 212/128: half strength,
        // then Cd + Cd; the depth write on the last draw.
        let mut st = blended(0, 0xff00_0000);
        st.ctx.alpha = 0x81;
        let p: Vec<Plan> = plans(&st, (512, 448), None, 212.0).collect();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].u.flags & 512, 512);
        assert!(!p[0].key.depth_write);
        assert_eq!(
            p[1].key.blend,
            Some((
                wgpu::BlendFactor::Dst,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add
            ))
        );
        assert_eq!((p[1].u.src_mode, p[1].u.c_kind, p[1].u.fix), (2, 2, 1.0));
        assert!(p[1].key.depth_write);
        // As never above 1.0: one draw.
        assert_eq!(plans(&st, (512, 448), None, 128.0).count(), 1);
        // With a D term (Cs·As + Cd) halving would be wrong: one draw.
        st.ctx.alpha = 0x48;
        assert_eq!(plans(&st, (512, 448), None, 212.0).count(), 1);
    }

    /// The terrain layers' module and pipeline, with the depth from the
    /// vertices and from the fragments: wgpu checks the shaders and how
    /// they fit the layout (no GPU needed).
    #[test]
    fn terrain_layers_pipelines_are_valid() {
        let clip = wgpu::Features::DEPTH_CLIP_CONTROL | wgpu::Features::CLIP_DISTANCES;
        for features in [wgpu::Features::empty(), clip] {
            let (dev, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor {
                required_features: features,
                ..Default::default()
            });
            let mut pipes = Pipelines::new(&dev);
            assert_eq!(pipes.clip_depth, features == clip);
            let key = PipeKey {
                blend: None,
                depth: wgpu::CompareFunction::GreaterEqual,
                depth_write: true,
                write: 0xf,
            };
            pipes.get_layers(&dev, key, None);
        }
    }

    /// A keyed pipeline's constants exist in each module that draws with
    /// them, and every fragment entry point compiles with them, with and
    /// without the clip-depth entry points and the lighting paths: naga's
    /// override pass, as the backends run it when they create the pipeline.
    #[test]
    fn keyed_fragment_stages_are_valid() {
        use wgpu::naga::{back::pipeline_constants::process_overrides, front::wgsl, valid};
        let key = FragKey {
            flags: 1 | 2 | 2048 | 16384,
            tfx: 1,
            atst: 6,
            side: 2,
            src_mode: 1,
            c_kind: 2,
        };
        let gpu = GPUVU_SOURCES.join("\n") + "\n" + NO_SHADOW;
        let layers = &["fs_terrain_layers", "fs_terrain_layers_nd"];
        let modules: [(String, &[&str], Option<u32>); 7] = [
            (include_str!("draw.wgsl").into(), &["fs"], None),
            (gpu.clone(), &["fs_gpu", "fs_gpu_nd"], Some(0)),
            (gpu, &["fs_gpu", "fs_gpu_nd"], Some(ALL_LIT_PATHS)),
            (clip_depth_source(), &["fs_gpu", "fs_gpu_nd"], Some(0)),
            (
                clip_depth_source(),
                &["fs_gpu", "fs_gpu_nd"],
                Some(ALL_LIT_PATHS),
            ),
            (layers_source(false), layers, None),
            (layers_source(true), layers, None),
        ];
        for (source, entries, lit) in modules {
            let module = wgsl::parse_str(&source).expect("WGSL");
            let info =
                valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all())
                    .validate(&module)
                    .expect("a valid module");
            let constants = fragment_constants(Some(key), lit)
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect();
            for &entry in entries {
                let stage = Some((wgpu::naga::ShaderStage::Fragment, entry));
                process_overrides(&module, &info, stage, &constants)
                    .unwrap_or_else(|e| panic!("{entry}: {e}"));
            }
        }
    }

    /// Draws that differ only in state their fragment stage does not read
    /// share a keyed pipeline; state it reads still tells them apart.
    #[test]
    fn frag_keys_leave_out_what_the_stage_does_not_read() {
        let u = |flags, tfx, atst, side| BatchU {
            flags,
            tfx,
            atst,
            side,
            ..Default::default()
        };
        let cpu = |u: BatchU| FragKey::of(&u, 0);
        // Untextured: TCC, the texture alpha flags, the depth-indexed texel
        // and the texture function are not read; textured, they are.
        assert_eq!(cpu(u(4, 0, 0, 0)), cpu(u(4 | 2 | 16 | 32 | 256, 3, 0, 0)));
        assert_ne!(cpu(u(1, 0, 0, 0)), cpu(u(1, 3, 0, 0)));
        assert_ne!(cpu(u(1, 0, 0, 0)), cpu(u(1 | 2, 0, 0, 0)));
        // The fixed texture alpha only with the texture alpha flag.
        assert_eq!(cpu(u(1, 0, 0, 0)), cpu(u(1 | 32, 0, 0, 0)));
        assert_ne!(cpu(u(1 | 16, 0, 0, 0)), cpu(u(1 | 16 | 32, 0, 0, 0)));
        // Which destination alpha passes only with the destination alpha test.
        assert_eq!(cpu(u(0, 0, 0, 0)), cpu(u(128, 0, 0, 0)));
        assert_ne!(cpu(u(64, 0, 0, 0)), cpu(u(64 | 128, 0, 0, 0)));
        // The alpha test only with a side to keep.
        assert_eq!(cpu(u(0, 0, 6, 0)), cpu(u(0, 0, 2, 0)));
        assert_ne!(cpu(u(0, 0, 6, 1)), cpu(u(0, 0, 2, 1)));
        // A lighting path's flag only where that path is compiled in (`LIT`
        // 1: the terrain's, flag 16384), never on the CPU-vertex stage.
        assert_eq!(cpu(u(16384, 0, 0, 0)), cpu(u(0, 0, 0, 0)));
        assert_eq!(
            FragKey::of(&u(16384, 0, 0, 0), 2),
            FragKey::of(&u(0, 0, 0, 0), 2)
        );
        assert_ne!(
            FragKey::of(&u(16384, 0, 0, 0), 1),
            FragKey::of(&u(0, 0, 0, 0), 1)
        );
        // The terrain layers: the glint flag only.
        let busy = BatchU {
            src_mode: 1,
            c_kind: 2,
            ..u(1 | 2 | 4 | 2048, 3, 6, 2)
        };
        assert_eq!(FragKey::layers(&busy), FragKey::layers(&u(2048, 0, 0, 0)));
        assert_ne!(FragKey::layers(&busy), FragKey::layers(&u(0, 0, 0, 0)));
    }

    /// Fragment code reads the keyed fields through the `b_*()` functions
    /// (draw.wgsl): a direct read takes the uniform in a keyed pipeline too,
    /// drawing the same but no longer compiled for its draws. (The shadow
    /// pass, shadow.wgsl, has no keyed pipelines.)
    #[test]
    fn shaders_read_keyed_fields_through_their_functions() {
        const FIELDS: [&str; 6] = ["flags", "tfx", "atst", "side", "src_mode", "c_kind"];
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "_.".contains(c));
        let sources = GPUVU_SOURCES
            .iter()
            .chain(&LAYERS_SOURCES)
            .chain(&[include_str!("gpuvu/clip_depth.wgsl")]);
        for source in sources {
            for line in source.lines() {
                let code = line.split("//").next().unwrap_or_default();
                if code.trim_start().starts_with("fn b_") {
                    continue;
                }
                for field in FIELDS {
                    let read = format!("b.{field}");
                    for (at, _) in code.match_indices(&read) {
                        let (before, after) = (&code[..at], &code[at + read.len()..]);
                        assert!(
                            word(before.chars().last()) || word(after.chars().next()),
                            "a direct read of {read}: {line}"
                        );
                    }
                }
            }
        }
    }

    /// A stale generic key is made before prewarm returns, with no
    /// background receiver left behind, and counts as asked for only once a
    /// draw asks for it.
    #[test]
    fn stale_generic_key_is_ready_without_background_work() {
        let (dev, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::empty(),
            ..Default::default()
        });
        let dir = std::env::temp_dir().join(format!("ssx3-sync-prewarm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.bin");
        let writer = || std::sync::Arc::new(persist::Writer::start().unwrap());
        let key = Prewarm::Gpu(
            PipeKey {
                blend: None,
                depth: wgpu::CompareFunction::GreaterEqual,
                depth_write: true,
                write: 15,
            },
            ssx3_render::gpu::Program::Mat5Snow,
            0,
            None,
        );
        let mut store = persist::KeyStore::at(path.clone(), 9, writer(), true);
        store.record(key);
        drop(store);
        let mut pipes = Pipelines::new(&dev);
        pipes.key_store = Some(persist::KeyStore::at(path.clone(), 10, writer(), false));
        pipes.prewarm_recorded(&dev);
        let Prewarm::Gpu(k, p, lit, _) = key else {
            unreachable!()
        };
        assert!(pipes.carried.contains_key(&key));
        assert!(pipes.prewarm_rx.is_none());
        assert!(pipes.key_store.as_ref().unwrap().unasked(key));
        assert_eq!(pipes.get_gpu(&dev, k, p, lit, None), None);
        assert!(pipes.gpu_cache.contains_key(&(k, p, lit, None)) && pipes.carried.is_empty());
        assert!(!pipes.key_store.as_ref().unwrap().unasked(key));
        // (The stale file's rewrite is on the writer thread: wait for it.)
        drop(pipes);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    /// A stale keyed variant goes through the background thread: its generic
    /// fallback pipeline is made before prewarm returns. Each counts as
    /// asked for only once a draw asks for it.
    #[test]
    fn keyed_stale_key_uses_the_background_thread() {
        let (dev, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::empty(),
            ..Default::default()
        });
        let dir = std::env::temp_dir().join(format!("ssx3-keyed-prewarm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.bin");
        let writer = || std::sync::Arc::new(persist::Writer::start().unwrap());
        let key = Prewarm::Gpu(
            PipeKey {
                blend: Some((
                    wgpu::BlendFactor::One,
                    wgpu::BlendFactor::DstAlpha,
                    wgpu::BlendOperation::Add,
                )),
                depth: wgpu::CompareFunction::GreaterEqual,
                depth_write: true,
                write: 15,
            },
            ssx3_render::gpu::Program::Mat5Snow,
            0,
            Some(FragKey {
                flags: 1,
                tfx: 1,
                atst: 6,
                side: 0,
                src_mode: 0,
                c_kind: 0,
            }),
        );
        let mut store = persist::KeyStore::at(path.clone(), 9, writer(), true);
        store.record(key);
        drop(store);
        let mut pipes = Pipelines::new(&dev);
        pipes.key_store = Some(persist::KeyStore::at(path.clone(), 10, writer(), false));
        pipes.prewarm_recorded(&dev);
        // Generic fallback made now:
        assert!(pipes.carried.contains_key(&key.generic()));
        // Keyed work went to the background thread:
        assert!(pipes.prewarm_rx.is_some());
        // What it makes waits to be asked for too (the fallback never is here).
        while pipes.prewarm_rx.is_some() {
            pipes.drain_prewarm();
            std::thread::yield_now();
        }
        assert!(pipes.carried.contains_key(&key) && !pipes.has(key));
        assert!(pipes.key_store.as_ref().unwrap().unasked(key));
        assert!(pipes.keyed_ready(&dev, key));
        assert!(!pipes.key_store.as_ref().unwrap().unasked(key));
        assert_eq!(pipes.key_store.as_ref().unwrap().keys(), vec![key]);
        // (The stale file's rewrite is on the writer thread: wait for it.)
        drop(pipes);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn fba_alone_needs_no_split() {
        // Alpha masked off (FBMSK 0xff000000): one colour draw.
        let p: Vec<Plan> = plans(&blended(1, 0xff00_0000), (512, 448), None, 128.0).collect();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].key.write, 7);
    }
}

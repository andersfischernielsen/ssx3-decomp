// The terrain's base layer and its lightmap in one draw (layers.rs). The
// game draws a Bezier patch, then the same triangles again with UV2 and
// the blend (Cd - Cs) · As: a lightmap that darkens by its colour and
// brightens by its alpha (As up to 2). Here the vertices are the lightmap
// pass's with the base draw's texture coordinates beside them, and the
// fragment stage computes both layers as `shade` does and blends them as
// the GS does, ((Cd - Cs) · As) >> 7 on what the frame would hold in 8 bits.
// The base draw is opaque, so nothing of the frame is read.

@group(2) @binding(0) var light_tex: texture_2d<f32>;
@group(2) @binding(1) var light_samp: sampler;

struct VLayers {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(linear) col: vec4<f32>,
    // The lightmap's STQ (the pass drawn).
    @location(1) @interpolate(linear) stq: vec3<f32>,
    @location(2) @interpolate(linear) fog: f32,
    @location(3) @interpolate(perspective) zw: vec2<f32>,
    @location(4) @interpolate(flat) zm: vec2<f32>,
    @location(5) @interpolate(perspective) wp: vec4<f32>,
    @location(6) @interpolate(perspective) nrm: vec4<f32>,
    // The base draw's STQ.
    @location(7) @interpolate(linear) base_stq: vec3<f32>,
}

// The base draw's STQ for vertex `vi` of call `c`, as `bezier_vertex` gave
// it. The base draw's data: the positions' own for the ST rewrite; for a
// full re-draw (its positions a copy, with UV2 as the UVs) the draw's
// before its own. layers.rs `geometry` checks exactly that, from the same
// uniforms: keep the two in sync.
fn layers_base_stq(vi: u32, c: u32) -> vec3<f32> {
    let info = uq(c, 7);
    let src = select(uq(c, 30).y, uq(c, 30).z, info.w != 0u);
    let base = select(src - 3u * info.z, src, info.y != 0u);
    var stq = vec3<f32>(0.0);
    if (info.x != 2u) {
        let v = (vi >> 2u) - 2u + (vi & 3u);
        let q = 1.0 / bz_clip(c, src, v).w;
        stq = bitcast<vec4<f32>>(data[base + 3u * v + 1u]).xyz * q;
    } else {
        // A clipped triangle's fan: the same polygon with the base draw's
        // UVs (a vertex `bezier_vertex` killed keeps its position; its STQ
        // does not matter).
        let i = vi >> 5u;
        let k = (vi & 31u) / 3u;
        let j = (vi & 31u) % 3u;
        let h0 = bz_clip(c, src, i - 2u);
        let h1 = bz_clip(c, src, i - 1u);
        let h2 = bz_clip(c, src, i);
        bz_poly[0] = BzVert(h0, bitcast<vec4<f32>>(data[base + 3u * (i - 2u) + 1u]));
        bz_poly[1] = BzVert(h1, bitcast<vec4<f32>>(data[base + 3u * (i - 1u) + 1u]));
        bz_poly[2] = BzVert(h2, bitcast<vec4<f32>>(data[base + 3u * i + 1u]));
        if (h0.w > 0.0 && h1.w > 0.0 && h2.w > 0.0) {
            let p = bz_poly[j];
            let q = 1.0 / p.p.w;
            stq = vec3<f32>(p.st.xy * q, q);
        } else {
            let n = bz_clipper();
            if (k + 2u < n) {
                let p = bz_poly[select(k + j, 0u, j == 0u)];
                stq = p.st.xyz * (1.0 / p.p.w);
            }
        }
    }
    let tx = fq(c, 29u);
    return vec3<f32>(stq.x * tx.x, stq.y * tx.y, stq.z);
}

@vertex
fn vs_terrain_layers(@builtin(vertex_index) k: u32, @builtin(instance_index) inst: u32) -> VLayers {
    cascade = inst;
    let c = call_of(k);
    let vi = call_index(k, c);
    let o = bezier_vertex(vi, c);
    return VLayers(o.pos, o.col, o.stq, o.fog, o.zw, o.zm, o.wp, o.nrm, layers_base_stq(vi, c));
}

// A layer's colour and alpha as `shade` computes them for the terrain (TFX
// modulate with TCC, no fog): the texel `ts` times the vertex colour.
// (A test evaluates this function's body and `layers_blend`'s, layers.rs:
// keep them to `let`s and one `return`.)
fn layers_texel(ts: vec4<f32>, col: vec4<f32>) -> vec4<f32> {
    let rgb = floor(col.rgb + COL_EPS);
    let a = floor(col.a + COL_EPS);
    let t = floor(ts * 255.0 + 0.5);
    return vec4<f32>(min(floor(t.rgb * rgb / 128.0), vec3<f32>(255.0)), min(floor(t.a * a / 128.0), 255.0));
}

// `v` as the GS fragment stage's helpers take it (snow glints, GS depth).
fn layers_vout(v: VLayers, stq: vec3<f32>) -> VOut {
    var o: VOut;
    o.pos = v.pos;
    o.stq = stq;
    o.zw = v.zw;
    o.zm = v.zm;
    return o;
}

// The GS's blend of the lightmap (`cs`, alpha `a`) over the base layer
// `cd`: ((Cd - Cs) · As) >> 7, clamped (COLCLAMP), on 8-bit values.
fn layers_blend(cd: vec3<f32>, cs: vec3<f32>, a: f32) -> vec3<f32> {
    return clamp(floor((cd - cs) * a / 128.0), vec3<f32>(0.0), vec3<f32>(255.0));
}

fn layers_color(v: VLayers) -> vec4<f32> {
    let base = layers_texel(textureSampleBias(tex, samp, v.base_stq.xy / v.base_stq.z, b.lod_bias), v.col);
    let light = layers_texel(textureSampleBias(light_tex, light_samp, v.stq.xy / v.stq.z, b.lod_bias), v.col);
    var cd = base.rgb;
    var cs = light.rgb;
    if ((b.flags & 2048u) != 0u) {
        cd = sparkle(cd, layers_vout(v, v.base_stq));
        cs = sparkle(cs, layers_vout(v, v.stq));
    }
    // What the frame holds of the base layer (8 bits), then the GS's blend.
    let rgb = layers_blend(floor(cd + 0.5), floor(cs + 0.5), light.a);
    return vec4<f32>(rgb / 255.0, base.a / 128.0);
}

// With the GS depth (as `fs_gpu`).
@fragment
fn fs_terrain_layers(v: VLayers) -> FsOut {
    var o: FsOut;
    o.color = layers_color(v);
    o.depth = gs_depth(layers_vout(v, v.stq));
    return o;
}

// With the depth from the vertices (as `fs_gpu_nd`).
@fragment
fn fs_terrain_layers_nd(v: VLayers) -> @location(0) vec4<f32> {
    return layers_color(v);
}

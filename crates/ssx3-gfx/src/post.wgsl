// ssx3-gfx: the renderer's own full-screen passes (options.rs), drawn on the
// 3D image before the HUD. Colours are the frame's stored values (sRGB-ish
// 0..1); the alpha channel (the GS's destination alpha) is never written.

struct P {
    // Source texel size (1 / source size).
    texel: vec2<f32>,
    // AO: target pixels per AO pixel across (4 at quarter resolution).
    stride: u32,
    strength: f32,
    dir: vec2<f32>,
    // Depth: the main target's size in pixels.
    size: vec2<f32>,
    // AO with the terrain camera: world → GS screen (homogeneous) and back,
    // (XYOFFSET/16, target pixels per GS pixel), (ZMAX + 1, Z per screen z).
    w2s: mat4x4<f32>,
    s2w: mat4x4<f32>,
    off: vec4<f32>,
    zp: vec4<f32>,
    // Sun shadows: rebased world → light clip, (towards the sun, strength),
    // (shadow-map texel in UV, normal offset in world units, -, -).
    light: mat4x4<f32>,
    sun: vec4<f32>,
    sp: vec4<f32>,
    // AO with the terrain camera: the camera, then the offset from it per
    // unit of view depth along target pixel (0, 0)'s ray, and its change per
    // target pixel in x and y (post.rs `ao_rays`).
    ray: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var depth: texture_depth_2d;
// A second image (the bloom composite: the frame before the bloom).
@group(0) @binding(4) var image: texture_2d<f32>;
// The shadow map (shadow.rs) and its comparison sampler.
@group(0) @binding(5) var smap: texture_depth_2d;
@group(0) @binding(6) var scmp: sampler_comparison;
// The AO's view depth, one per AO pixel (fs_ao_depth).
@group(0) @binding(7) var ao_depth: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle covering the target.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VOut;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn tex(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb;
}

// ---------------------------------------------------------------- FXAA
// FXAA 3.11 (quality preset 12-ish): edge direction from the luma
// neighbourhood, a search along the edge, a blend across it.
@fragment
fn fs_fxaa(v: VOut) -> @location(0) vec4<f32> {
    let t = p.texel;
    let uv = v.uv;
    let rgbM = tex(uv);
    let lM = luma(rgbM);
    let lN = luma(tex(uv + vec2<f32>(0.0, -t.y)));
    let lS = luma(tex(uv + vec2<f32>(0.0, t.y)));
    let lE = luma(tex(uv + vec2<f32>(t.x, 0.0)));
    let lW = luma(tex(uv + vec2<f32>(-t.x, 0.0)));
    let lMax = max(lM, max(max(lN, lS), max(lE, lW)));
    let lMin = min(lM, min(min(lN, lS), min(lE, lW)));
    let range = lMax - lMin;
    if (range < max(0.0312, lMax * 0.125)) {
        return vec4<f32>(rgbM, 1.0);
    }
    let lNW = luma(tex(uv + vec2<f32>(-t.x, -t.y)));
    let lNE = luma(tex(uv + vec2<f32>(t.x, -t.y)));
    let lSW = luma(tex(uv + vec2<f32>(-t.x, t.y)));
    let lSE = luma(tex(uv + vec2<f32>(t.x, t.y)));
    // Sub-pixel aliasing amount.
    let lAvg = (2.0 * (lN + lS + lE + lW) + lNW + lNE + lSW + lSE) / 12.0;
    let sub = clamp(abs(lAvg - lM) / range, 0.0, 1.0);
    let subBlend = smoothstep(0.0, 1.0, sub) * smoothstep(0.0, 1.0, sub) * 0.75;
    // Horizontal or vertical edge.
    let edgeH = abs(lNW + lNE - 2.0 * lN) + 2.0 * abs(lW + lE - 2.0 * lM) + abs(lSW + lSE - 2.0 * lS);
    let edgeV = abs(lNW + lSW - 2.0 * lW) + 2.0 * abs(lN + lS - 2.0 * lM) + abs(lNE + lSE - 2.0 * lE);
    let horz = edgeH >= edgeV;
    var step = select(t.x, t.y, horz);
    let l1 = select(lW, lN, horz);
    let l2 = select(lE, lS, horz);
    let g1 = abs(l1 - lM);
    let g2 = abs(l2 - lM);
    var lEdge = 0.0;
    var grad = 0.0;
    if (g1 >= g2) {
        step = -step;
        lEdge = 0.5 * (l1 + lM);
        grad = g1;
    } else {
        lEdge = 0.5 * (l2 + lM);
        grad = g2;
    }
    var uvE = uv;
    var along = vec2<f32>(t.x, 0.0);
    if (horz) {
        uvE.y = uvE.y + step * 0.5;
    } else {
        uvE.x = uvE.x + step * 0.5;
        along = vec2<f32>(0.0, t.y);
    }
    // Search both ways along the edge for its ends.
    let gScaled = grad * 0.25;
    var uvP = uvE + along;
    var uvN = uvE - along;
    var dP = luma(tex(uvP)) - lEdge;
    var dN = luma(tex(uvN)) - lEdge;
    var doneP = abs(dP) >= gScaled;
    var doneN = abs(dN) >= gScaled;
    let steps = array<f32, 8>(1.0, 1.5, 2.0, 2.0, 2.0, 4.0, 8.0, 8.0);
    for (var i = 0; i < 8; i = i + 1) {
        if (doneP && doneN) {
            break;
        }
        if (!doneP) {
            uvP = uvP + along * steps[i];
            dP = luma(tex(uvP)) - lEdge;
            doneP = abs(dP) >= gScaled;
        }
        if (!doneN) {
            uvN = uvN - along * steps[i];
            dN = luma(tex(uvN)) - lEdge;
            doneN = abs(dN) >= gScaled;
        }
    }
    let distP = select(uvP.x - uv.x, uvP.y - uv.y, !horz);
    let distN = select(uv.x - uvN.x, uv.y - uvN.y, !horz);
    let dist = min(distP, distN);
    let span = distP + distN;
    let mSmaller = (lM - lEdge) < 0.0;
    let goodSpan = select((dN < 0.0) != mSmaller, (dP < 0.0) != mSmaller, distP < distN);
    var off = select(0.0, 0.5 - dist / span, goodSpan);
    off = max(off, subBlend);
    var uvF = uv;
    if (horz) {
        uvF.y = uvF.y + off * step;
    } else {
        uvF.x = uvF.x + off * step;
    }
    return vec4<f32>(tex(uvF), 1.0);
}

// ---------------------------------------------------------------- bloom
// Bright pass and the first downsample: a 13-tap box filter of the colour
// above a soft threshold.
@fragment
fn fs_bright(v: VOut) -> @location(0) vec4<f32> {
    let t = p.texel;
    var c = vec3<f32>(0.0);
    c = c + tex(v.uv) * 0.5;
    c = c + (tex(v.uv + vec2<f32>(-t.x, -t.y)) + tex(v.uv + vec2<f32>(t.x, -t.y)) + tex(v.uv + vec2<f32>(-t.x, t.y)) + tex(v.uv + vec2<f32>(t.x, t.y))) * 0.125;
    let lin = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
    let l = max(lin.r, max(lin.g, lin.b));
    // Soft knee around the threshold.
    // (Above snow white: only real highlights glow.)
    let th = 0.92;
    let knee = 0.08;
    var s = clamp(l - th + knee, 0.0, 2.0 * knee);
    s = s * s / (4.0 * knee + 1e-4);
    let w = max(s, l - th) / max(l, 1e-4);
    return vec4<f32>(lin * w, 1.0);
}

// Dual-filter downsample (Kawase): centre and four diagonal taps.
@fragment
fn fs_down(v: VOut) -> @location(0) vec4<f32> {
    let t = p.texel * 0.5;
    var c = tex(v.uv) * 4.0;
    c = c + tex(v.uv + vec2<f32>(-t.x, -t.y)) + tex(v.uv + vec2<f32>(t.x, -t.y)) + tex(v.uv + vec2<f32>(-t.x, t.y)) + tex(v.uv + vec2<f32>(t.x, t.y));
    return vec4<f32>(c / 8.0, 1.0);
}

// Dual-filter upsample: eight taps, added onto the level above.
@fragment
fn fs_up(v: VOut) -> @location(0) vec4<f32> {
    let t = p.texel * 0.5;
    var c = vec3<f32>(0.0);
    c = c + tex(v.uv + vec2<f32>(-t.x * 2.0, 0.0));
    c = c + tex(v.uv + vec2<f32>(-t.x, t.y)) * 2.0;
    c = c + tex(v.uv + vec2<f32>(0.0, t.y * 2.0));
    c = c + tex(v.uv + vec2<f32>(t.x, t.y)) * 2.0;
    c = c + tex(v.uv + vec2<f32>(t.x * 2.0, 0.0));
    c = c + tex(v.uv + vec2<f32>(t.x, -t.y)) * 2.0;
    c = c + tex(v.uv + vec2<f32>(0.0, -t.y * 2.0));
    c = c + tex(v.uv + vec2<f32>(-t.x, -t.y)) * 2.0;
    return vec4<f32>(c / 12.0, 1.0);
}

// The image (binding 4) with the blurred bright light (src) added in
// linear light.
@fragment
fn fs_bloom_mix(v: VOut) -> @location(0) vec4<f32> {
    let base = textureSampleLevel(image, samp, v.uv, 0.0).rgb;
    let lin = pow(max(base, vec3<f32>(0.0)), vec3<f32>(2.2)) + tex(v.uv) * p.strength;
    return vec4<f32>(pow(clamp(lin, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)), 1.0);
}

// ---------------------------------------------------------------- AO
// Depth-only ambient occlusion. The depth buffer holds the GS's Z scaled to
// 0..1, larger nearer (proportional to 1/w): view depth is taken as 1/z.
// Samples in a disc whose screen radius shrinks with distance; a sample
// occludes when it is nearer than the pixel by a fraction of the pixel's
// depth, within a range (so distant geometry does not darken edges).
fn vdepth(q: vec2<i32>) -> f32 {
    let qs = clamp(q, vec2<i32>(0), vec2<i32>(p.size) - vec2<i32>(1));
    let z = textureLoad(depth, qs, 0);
    if (p.zp.x > 0.0) {
        // Exact: the view depth (homogeneous w) of the reconstructed point.
        return max(view_w(vec2<f32>(qs) + 0.5, z), 1e-4);
    }
    return 1.0 / max(z, 1e-7);
}

// The view depth of target pixel `px` at depth `d` (terrain camera).
fn view_w(px: vec2<f32>, d: f32) -> f32 {
    let x = px.x / p.off.z - 0.5 + p.off.x;
    let y = px.y / p.off.w - 0.5 + p.off.y;
    let z = d * p.zp.x / p.zp.y;
    let h = p.s2w * vec4<f32>(x, y, z, 1.0);
    let w = h.xyz / h.w;
    return (p.w2s * vec4<f32>(w, 1.0)).w;
}

// The view depth once per AO pixel (of the target pixel it stands for), for
// the other AO passes.
@fragment
fn fs_ao_depth(v: VOut) -> @location(0) vec4<f32> {
    let k = i32(max(p.stride, 1u));
    return vec4<f32>(vdepth(ao_target(vec2<i32>(v.pos.xy), k)), 0.0, 0.0, 1.0);
}

// Pixel `q`'s view depth (fs_ao_depth, at full resolution).
fn view_depth(q: vec2<i32>) -> f32 {
    let qs = clamp(q, vec2<i32>(0), vec2<i32>(p.size) - vec2<i32>(1));
    return textureLoad(ao_depth, qs, 0).r;
}

// Pixel `q`'s position relative to the camera (terrain camera): its view
// depth along its ray.
fn rpos(q: vec2<i32>) -> vec3<f32> {
    let qs = clamp(q, vec2<i32>(0), vec2<i32>(p.size) - vec2<i32>(1));
    let c = vec2<f32>(qs) + 0.5;
    let w = textureLoad(ao_depth, qs, 0).r;
    return w * (p.ray[1].xyz + c.x * p.ray[2].xyz + c.y * p.ray[3].xyz);
}

// World position of pixel `q` (terrain camera).
fn wpos(q: vec2<i32>) -> vec3<f32> {
    let qs = clamp(q, vec2<i32>(0), vec2<i32>(p.size) - vec2<i32>(1));
    return to_world(vec2<f32>(qs) + 0.5, textureLoad(depth, qs, 0)).xyz;
}

// Surface normal at target pixel `px` whose camera-relative position is
// `pc`, from the neighbours' positions (the shorter difference each way so
// no normal spans a depth edge), facing the camera. At the outermost rows
// and columns the clamped neighbour is `px` itself, so that difference is
// zero: fall back to the other side instead of normalising a zero cross
// product. If both sides are the pixel itself, face the camera. The edge
// difference is set to zero by coordinate below: on some backends the
// recomputed position differs from `pc` in the last bits, so the zero
// tests further down would otherwise never fire at the edge.
fn surf_normal(px: vec2<i32>, pc: vec3<f32>) -> vec3<f32> {
    let last = vec2<i32>(p.size) - vec2<i32>(1);
    var rx = rpos(px + vec2<i32>(1, 0)) - pc;
    var lx = pc - rpos(px - vec2<i32>(1, 0));
    var dy = rpos(px + vec2<i32>(0, 1)) - pc;
    var uy = pc - rpos(px - vec2<i32>(0, 1));
    if (px.x >= last.x) {
        rx = vec3<f32>(0.0);
    }
    if (px.x <= 0) {
        lx = vec3<f32>(0.0);
    }
    if (px.y >= last.y) {
        dy = vec3<f32>(0.0);
    }
    if (px.y <= 0) {
        uy = vec3<f32>(0.0);
    }
    var ex = select(lx, rx, dot(rx, rx) < dot(lx, lx));
    if (dot(ex, ex) == 0.0) {
        ex = rx + lx;
    }
    var ey = select(uy, dy, dot(dy, dy) < dot(uy, uy));
    if (dot(ey, ey) == 0.0) {
        ey = dy + uy;
    }
    let c = cross(ex, ey);
    if (dot(c, c) == 0.0) {
        if (dot(pc, pc) == 0.0) {
            return vec3<f32>(0.0, 0.0, 1.0);
        }
        return normalize(-pc);
    }
    var n = normalize(c);
    // Towards the camera.
    if (dot(n, pc) > 0.0) {
        n = -n;
    }
    return n;
}

// With the camera: occlusion at target pixel `px` by the points above the
// surface's tangent plane within a world-space radius, from `ns` samples,
// their pattern rotated by `noise`.
// (Positions relative to the camera: only their differences matter, but
// the screen radius needs the world one.)
fn ao_world(px: vec2<i32>, noise: f32, ns: i32) -> f32 {
    let pc = rpos(px);
    let n = surf_normal(px, pc);
    // World radius, and its size on screen.
    let rw = 80.0;
    let pw = p.ray[0].xyz + pc;
    let s0 = to_screen(pw).xy;
    let rpx = max(max(length(to_screen(pw + vec3<f32>(rw, 0.0, 0.0)).xy - s0), length(to_screen(pw + vec3<f32>(0.0, rw, 0.0)).xy - s0)), length(to_screen(pw + vec3<f32>(0.0, 0.0, rw)).xy - s0));
    let r = clamp(rpx, 2.0, p.size.y * 0.08);
    var occ = 0.0;
    for (var i = 0; i < ns; i = i + 1) {
        let fi = f32(i);
        let a = (fi + noise) * 2.3999632;
        let rr = r * sqrt((fi + 0.5) / f32(ns));
        let d = rpos(px + vec2<i32>(vec2<f32>(cos(a), sin(a)) * rr)) - pc;
        let l2 = dot(d, d);
        let fall = max(1.0 - l2 / (4.0 * rw * rw), 0.0);
        occ = occ + max(dot(d, n) / sqrt(l2 + 1e-4) - 0.15, 0.0) * fall;
    }
    return clamp(1.0 - p.strength * 3.0 * occ / f32(ns), 0.0, 1.0);
}

// The AO at target pixel `px` from `ns` samples, their pattern rotated by
// `noise`.
fn ao_at(px: vec2<i32>, noise: f32, ns: i32) -> f32 {
    let z = textureLoad(depth, px, 0);
    if (z <= 1e-6) {
        return 1.0;
    }
    if (p.zp.x > 0.0) {
        return ao_world(px, noise, ns);
    }
    let d = view_depth(px);
    let r = p.size.y * 0.045;
    var occ = 0.0;
    for (var i = 0; i < ns; i = i + 1) {
        let fi = f32(i);
        let a = (fi + noise) * 2.3999632;
        let rr = r * sqrt((fi + 0.5) / f32(ns));
        let o = vec2<f32>(cos(a), sin(a)) * rr;
        let ds = view_depth(px + vec2<i32>(o));
        let diff = (d - ds) / d;
        if (diff > 0.004 && diff < 0.25) {
            occ = occ + 1.0 - smoothstep(0.08, 0.25, diff);
        }
    }
    let ao = 1.0 - p.strength * occ / f32(ns);
    return clamp(ao, 0.0, 1.0);
}

// Quarter resolution. fs_ao_depth has one view depth per AO pixel there, so
// that the small passes never read a full-size texture one pixel in sixteen
// (most of what they cost on a mobile GPU). The functions below are the ones
// above with their reads changed: the samples take the nearest AO pixel's
// position from fs_ao_depth, the pixel itself and its normal come from the
// depth buffer.

// The AO pixel nearest target pixel `q`: `q` clamped to the target, then
// rounded to the nearest represented pixel (half-way goes to the higher
// one), clamped to the AO image. Pure (no texture reads) so the unit tests
// can evaluate it.
fn ao_index(q: vec2<i32>, k: i32, size: vec2<i32>, ao_size: vec2<i32>) -> vec2<i32> {
    let qs = clamp(q, vec2<i32>(0), size - vec2<i32>(1));
    return min((qs + vec2<i32>(k / 2)) / k, ao_size - vec2<i32>(1));
}

// The target pixel AO pixel `a` stands for.
fn ao_target(a: vec2<i32>, k: i32) -> vec2<i32> {
    return a * k;
}

// Which of surf_normal_z's neighbour differences the screen edge clamps to
// the pixel itself, so they must be zero: (right, left, below, above).
fn edge_zero(px: vec2<i32>, size: vec2<i32>) -> vec4<bool> {
    let last = size - vec2<i32>(1);
    return vec4<bool>(px.x >= last.x, px.x <= 0, px.y >= last.y, px.y <= 0);
}

// The position of the AO pixel nearest target pixel `q` (of the target pixel
// that AO pixel stands for), from fs_ao_depth.
fn rpos_ao(q: vec2<i32>) -> vec3<f32> {
    let k = i32(max(p.stride, 1u));
    let a = ao_index(q, k, vec2<i32>(p.size), vec2<i32>(textureDimensions(ao_depth)));
    let c = vec2<f32>(ao_target(a, k)) + 0.5;
    let w = textureLoad(ao_depth, a, 0).r;
    return w * (p.ray[1].xyz + c.x * p.ray[2].xyz + c.y * p.ray[3].xyz);
}

// rpos from the depth buffer.
fn rpos_z(q: vec2<i32>) -> vec3<f32> {
    let qs = clamp(q, vec2<i32>(0), vec2<i32>(p.size) - vec2<i32>(1));
    let c = vec2<f32>(qs) + 0.5;
    let w = vdepth(qs);
    return w * (p.ray[1].xyz + c.x * p.ray[2].xyz + c.y * p.ray[3].xyz);
}

// surf_normal from the depth buffer. At the screen edge the clamped
// neighbour is `px` itself, so its difference is zero; set it explicitly,
// as two evaluations of one position need not round alike.
fn surf_normal_z(px: vec2<i32>, pc: vec3<f32>) -> vec3<f32> {
    var rx = rpos_z(px + vec2<i32>(1, 0)) - pc;
    var lx = pc - rpos_z(px - vec2<i32>(1, 0));
    var dy = rpos_z(px + vec2<i32>(0, 1)) - pc;
    var uy = pc - rpos_z(px - vec2<i32>(0, 1));
    let ez = edge_zero(px, vec2<i32>(p.size));
    if (ez.x) {
        rx = vec3<f32>(0.0);
    }
    if (ez.y) {
        lx = vec3<f32>(0.0);
    }
    if (ez.z) {
        dy = vec3<f32>(0.0);
    }
    if (ez.w) {
        uy = vec3<f32>(0.0);
    }
    var ex = select(lx, rx, dot(rx, rx) < dot(lx, lx));
    if (dot(ex, ex) == 0.0) {
        ex = rx + lx;
    }
    var ey = select(uy, dy, dot(dy, dy) < dot(uy, uy));
    if (dot(ey, ey) == 0.0) {
        ey = dy + uy;
    }
    let c = cross(ex, ey);
    if (dot(c, c) == 0.0) {
        if (dot(pc, pc) == 0.0) {
            return vec3<f32>(0.0, 0.0, 1.0);
        }
        return normalize(-pc);
    }
    var n = normalize(c);
    // Towards the camera.
    if (dot(n, pc) > 0.0) {
        n = -n;
    }
    return n;
}

// ao_world: the samples from fs_ao_depth.
fn ao_world_fast(px: vec2<i32>, noise: f32, ns: i32) -> f32 {
    let pc = rpos_z(px);
    let n = surf_normal_z(px, pc);
    // World radius, and its size on screen.
    let world_radius = 80.0;
    let golden_angle = 2.3999632;
    let sample_bias = 0.15;
    let pw = p.ray[0].xyz + pc;
    let s0 = to_screen(pw).xy;
    let rpx = max(max(length(to_screen(pw + vec3<f32>(world_radius, 0.0, 0.0)).xy - s0), length(to_screen(pw + vec3<f32>(0.0, world_radius, 0.0)).xy - s0)), length(to_screen(pw + vec3<f32>(0.0, 0.0, world_radius)).xy - s0));
    let r = clamp(rpx, 2.0, p.size.y * 0.08);
    var occ = 0.0;
    for (var i = 0; i < ns; i = i + 1) {
        let fi = f32(i);
        let a = (fi + noise) * golden_angle;
        let rr = r * sqrt((fi + 0.5) / f32(ns));
        let d = rpos_ao(px + vec2<i32>(vec2<f32>(cos(a), sin(a)) * rr)) - pc;
        let l2 = dot(d, d);
        let fall = max(1.0 - l2 / (4.0 * world_radius * world_radius), 0.0);
        occ = occ + max(dot(d, n) / sqrt(l2 + 1e-4) - sample_bias, 0.0) * fall;
    }
    return clamp(1.0 - p.strength * 3.0 * occ / f32(ns), 0.0, 1.0);
}

// ao_at at quarter resolution.
fn ao_at_fast(px: vec2<i32>, noise: f32, ns: i32) -> f32 {
    let z = textureLoad(depth, px, 0);
    if (z <= 1e-6) {
        return 1.0;
    }
    if (p.zp.x > 0.0) {
        return ao_world_fast(px, noise, ns);
    }
    let d = vdepth(px);
    let screen_radius = p.size.y * 0.045;
    let golden_angle = 2.3999632;
    var occ = 0.0;
    for (var i = 0; i < ns; i = i + 1) {
        let fi = f32(i);
        let a = (fi + noise) * golden_angle;
        let rr = screen_radius * sqrt((fi + 0.5) / f32(ns));
        let o = vec2<f32>(cos(a), sin(a)) * rr;
        let ds = vdepth(px + vec2<i32>(o));
        let diff = (d - ds) / d;
        if (diff > 0.004 && diff < 0.25) {
            occ = occ + 1.0 - smoothstep(0.08, 0.25, diff);
        }
    }
    let ao = 1.0 - p.strength * occ / f32(ns);
    return clamp(ao, 0.0, 1.0);
}

// Interleaved gradient noise: rotates the sample pattern per AO pixel.
fn ao_noise(pos: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_ao(v: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(ao_at(vec2<i32>(v.pos.xy), ao_noise(v.pos.xy), 12)), 1.0);
}

// Quarter resolution, 6 samples: each AO pixel is the AO of the target
// pixel at four times its position.
@fragment
fn fs_ao_fast(v: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(ao_at_fast(ao_target(vec2<i32>(v.pos.xy), 4), ao_noise(v.pos.xy), 6)), 1.0);
}

// Separable blur of the AO (in AO pixels), edge-aware by depth. At full
// resolution the second pass writes the AO as a colour, multiplied onto the
// image (blend: dst × src).
@fragment
fn fs_ao_blur(v: VOut) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    let px = vec2<i32>(v.pos.xy);
    let d0 = textureLoad(ao_depth, px, 0).r;
    var sum = 0.0;
    var wsum = 0.0;
    for (var i = -4; i <= 4; i = i + 1) {
        let q = clamp(px + vec2<i32>(p.dir * f32(i)), vec2<i32>(0), last);
        let w = exp(-f32(i * i) / 8.0) * select(0.0, 1.0, abs(textureLoad(ao_depth, q, 0).r - d0) / d0 < 0.05);
        sum = sum + textureLoad(src, q, 0).r * w;
        wsum = wsum + w;
    }
    return vec4<f32>(vec3<f32>(sum / max(wsum, 1e-4)), 1.0);
}

// Quarter resolution: this pixel's AO from the four nearest AO pixels,
// weighted by distance and by how near their view depth is to this pixel's
// (so the AO does not cross depth edges), multiplied onto the image.
@fragment
fn fs_ao_up(v: VOut) -> @location(0) vec4<f32> {
    let k = i32(max(p.stride, 1u));
    let px = vec2<i32>(v.pos.xy);
    if (textureLoad(depth, px, 0) <= 1e-6) {
        return vec4<f32>(1.0);
    }
    let d0 = vdepth(px);
    let base = px / k;
    // 0 on an AO pixel's own target pixel, else partway to the next.
    let f = vec2<f32>(px - base * k) / f32(k);
    let last = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    var sum = 0.0;
    var wsum = 0.0;
    for (var j = 0; j < 4; j = j + 1) {
        let o = vec2<i32>(j & 1, j >> 1u);
        let q = min(base + o, last);
        let fo = vec2<f32>(o);
        let wb = mix(1.0 - f.x, f.x, fo.x) * mix(1.0 - f.y, f.y, fo.y);
        let w = wb / (1e-3 + abs(textureLoad(ao_depth, q, 0).r - d0) / d0);
        sum = sum + textureLoad(src, q, 0).r * w;
        wsum = wsum + w;
    }
    return vec4<f32>(vec3<f32>(sum / max(wsum, 1e-8)), 1.0);
}

// ---------------------------------------------------------------- camera
// The terrain camera's mapping between target pixels and world positions.
fn to_world(px: vec2<f32>, d: f32) -> vec4<f32> {
    // Target pixel → GS screen (pixels + XYOFFSET), depth → screen z.
    // (The GS samples pixels at integer coordinates, the GPU at centres.)
    let x = px.x / p.off.z - 0.5 + p.off.x;
    let y = px.y / p.off.w - 0.5 + p.off.y;
    let z = d * p.zp.x / p.zp.y;
    let h = p.s2w * vec4<f32>(x, y, z, 1.0);
    return vec4<f32>(h.xyz / h.w, 1.0);
}

// The view depth (homogeneous w) of a world point, and its target pixel.
fn to_screen(w: vec3<f32>) -> vec4<f32> {
    let h = p.w2s * vec4<f32>(w, 1.0);
    let s = h.xyz / h.w;
    return vec4<f32>((s.x - p.off.x + 0.5) * p.off.z, (s.y - p.off.y + 0.5) * p.off.w, h.w, s.z);
}

// ---------------------------------------------------------------- shadows
// How much sun reaches world point `w` (normal `n`): the shadow map,
// 5×5 percentage-closer filtered; outside the map, all of it.
fn sun_lit(w: vec3<f32>, n: vec3<f32>) -> f32 {
    let lc = p.light * vec4<f32>(w + n * p.sp.y, 1.0);
    let uv = vec2<f32>(lc.x * 0.5 + 0.5, 0.5 - lc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || lc.z > 1.0 || lc.z < 0.0) {
        return 1.0;
    }
    var s = 0.0;
    for (var i = -2; i <= 2; i = i + 1) {
        for (var j = -2; j <= 2; j = j + 1) {
            s = s + textureSampleCompareLevel(smap, scmp, uv + vec2<f32>(f32(i), f32(j)) * p.sp.x, lc.z);
        }
    }
    return s / 25.0;
}

// The shadow factor, multiplied onto the image. Surfaces turned away from
// the sun are left alone: the game's baked lighting already darkens them.
@fragment
fn fs_shadow_apply(v: VOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(v.pos.xy);
    let z = textureLoad(depth, px, 0);
    if (z <= 1e-6) {
        return vec4<f32>(1.0);
    }
    let pc = wpos(px);
    let rx = wpos(px + vec2<i32>(1, 0)) - pc;
    let lx = pc - wpos(px - vec2<i32>(1, 0));
    let dy = wpos(px + vec2<i32>(0, 1)) - pc;
    let uy = pc - wpos(px - vec2<i32>(0, 1));
    let ex = select(lx, rx, dot(rx, rx) < dot(lx, lx));
    let ey = select(uy, dy, dot(dy, dy) < dot(uy, uy));
    var n = normalize(cross(ex, ey));
    let s0 = to_screen(pc).xy;
    let to_cam = normalize(to_world(s0, 0.9).xyz - to_world(s0, 0.0001).xyz);
    if (dot(n, to_cam) < 0.0) {
        n = -n;
    }
    // Debug views (SSX3_GFX_SHOW=shadow-map / world / normal).
    if (p.sp.z == 1.0) {
        let uv = v.pos.xy / p.size;
        let d = textureLoad(smap, vec2<i32>(uv * vec2<f32>(textureDimensions(smap))), 0);
        return vec4<f32>(vec3<f32>(fract(d * 8.0)), 1.0);
    }
    if (p.sp.z == 2.0) {
        return vec4<f32>(fract(pc / 1000.0), 1.0);
    }
    if (p.sp.z == 3.0) {
        return vec4<f32>(n * 0.5 + 0.5, 1.0);
    }
    if (p.sp.z >= 4.0) {
        let lc = p.light * vec4<f32>(pc, 1.0);
        let uv = vec2<f32>(lc.x * 0.5 + 0.5, 0.5 - lc.y * 0.5);
        if (p.sp.z == 4.0) {
            return vec4<f32>(fract(uv * 4.0), clamp(lc.z, 0.0, 1.0), 1.0);
        }
        let d = textureLoad(smap, vec2<i32>(clamp(uv, vec2<f32>(0.0), vec2<f32>(0.999)) * vec2<f32>(textureDimensions(smap))), 0);
        return vec4<f32>(clamp((lc.z - d) * 200.0, 0.0, 1.0), clamp((d - lc.z) * 200.0, 0.0, 1.0), 0.0, 1.0);
    }
    let ndl = dot(n, p.sun.xyz);
    let lit = mix(1.0, sun_lit(pc, n), smoothstep(0.0, 0.2, ndl));
    return vec4<f32>(vec3<f32>(1.0 - p.sun.w * (1.0 - lit)), 1.0);
}

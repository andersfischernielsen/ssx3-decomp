// The clip-depth vertices of the terrain's two layers (terrain_layers.wgsl;
// draw.rs `layers_source`): its entry point (renamed `vsb_terrain_layers`)
// with the GS depth as the position's z, as clip_depth.wgsl does for the
// programs. (`VLayers` with the clip distances: keep the two in sync.)

struct VLayersClip {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(linear) col: vec4<f32>,
    @location(1) @interpolate(linear) stq: vec3<f32>,
    @location(2) @interpolate(linear) fog: f32,
    @location(3) @interpolate(perspective) zw: vec2<f32>,
    @location(4) @interpolate(flat) zm: vec2<f32>,
    @location(5) @interpolate(perspective) wp: vec4<f32>,
    @location(6) @interpolate(perspective) nrm: vec4<f32>,
    @location(7) @interpolate(linear) base_stq: vec3<f32>,
    @builtin(clip_distances) cd: array<f32, 2>,
}

@vertex
fn vs_terrain_layers(@builtin(vertex_index) k: u32, @builtin(instance_index) inst: u32) -> VLayersClip {
    let v = vsb_terrain_layers(k, inst);
    var o: VOut;
    o.pos = v.pos;
    o.zw = v.zw;
    o.zm = v.zm;
    let c = clip_depth(o);
    return VLayersClip(c.pos, v.col, v.stq, v.fog, v.zw, v.zm, v.wp, v.nrm, v.base_stq, c.cd);
}

use ssx3_core::view;
use ssx3_ee_rt::Cpu;

/// Updates can replace the TV display format (notably the intro's animated
/// letterbox). Set the host projection after updates, before this module
/// builds its camera and culling matrices, not at the previous frame's flip.
pub(super) fn apply(c: &mut Cpu, module: u32) {
    let (aspect, fov) = (view::aspect(), view::fov());
    if aspect <= 0.0 && fov == 1.0 {
        return;
    }
    let gm = c.bus.ram_u32(ssx3_render::frame::addr::GM_PTR);
    if gm == 0 {
        return;
    }
    let [x, y] = view::projection_scales(c.bus.ram_u32(module), aspect, fov);
    // tTVDisplayFormat: anamorphic, no vertical offset, full height, X/Y scales.
    c.bus.write32(gm + 0x6b94, 2);
    c.bus.write32(gm + 0x6b98, 0);
    c.bus.write32(gm + 0x6b9c, 1.0f32.to_bits());
    c.bus.write32(gm + 0x6ba0, x.to_bits());
    c.bus.write32(gm + 0x6ba4, y.to_bits());
}

//! Value inputs for the preview camera's legacy algorithm boundary.

use super::{
    BUILD_OUTPUT_VIEW, COMPUTE_ANGLES, Cpu, DEFAULT3_CTOR, DEFAULT3_DTOR, FpuF32, GET_VIEW, R, V4,
    VuF32, build_view_matrix, gcall, rdq,
};

use ssx3_game_base::race::{camera_base, with_chase};
use ssx3_game_base::scratch::lend;

const LEGACY_ABI_BYTES: u32 = 0x450;
const OUTPUT_VIEW: u32 = 0x390;
const VIEW_ROTATION: u32 = 0x10;

enum Inputs {
    Addresses { position: u32, look: u32 },
    Values { position: V4, look: V4 },
}

pub fn snap_to_default_chase_view(
    c: &mut Cpu,
    camera: u32,
    position: [VuF32; 4],
    look: [VuF32; 4],
) -> R<()> {
    legacy_algorithm_bridge(c, camera, Inputs::Values { position, look })
}

pub(super) fn from_addresses(c: &mut Cpu, camera: u32, position: u32, look: u32) -> R<()> {
    // The two vectors may point into the camera's own block.
    c.release_object(camera);
    legacy_algorithm_bridge(c, camera, Inputs::Addresses { position, look })
}

fn legacy_algorithm_bridge(c: &mut Cpu, camera: u32, inputs: Inputs) -> R<()> {
    // The external algorithm methods still require their object and GetView output in RAM:
    // the algorithm is lent guest memory (the old frame's size).
    lend(c, LEGACY_ABI_BYTES, |c, buffer| {
        snap(c, camera, buffer, inputs)
    })
}

fn snap(c: &mut Cpu, camera: u32, algorithm: u32, inputs: Inputs) -> R<()> {
    gcall(c, DEFAULT3_CTOR, [algorithm])?;
    let (position, look) = match inputs {
        // Either can point into a typed chase algorithm (the camera's own).
        Inputs::Addresses { position, look } => c.peek_at(&[position, look], |c| {
            let look = rdq(c, look);
            (rdq(c, position), look)
        }),
        Inputs::Values { position, look } => (position, look),
    };
    // The constructor made the frame's algorithm a typed object.
    with_chase(c, algorithm, |a| {
        let one = FpuF32::ONE.0;
        a.target_pos = look.map(|l| l.0);
        a.position = position.map(|l| l.0);
        a.position[3] = one;
        a.target_pos[3] = one;
    });
    gcall(c, COMPUTE_ANGLES, [algorithm, 1])?;
    gcall(c, BUILD_OUTPUT_VIEW, [algorithm])?;
    let output = algorithm + OUTPUT_VIEW;
    gcall(c, GET_VIEW, [output, algorithm])?;
    let position = rdq(c, output);
    let rotation = rdq(c, output + VIEW_ROTATION);
    camera_base(c, camera, |g| {
        g.eye = position.map(|l| l.0);
        g.orientation = rotation.map(|l| l.0);
    });
    build_view_matrix(c, camera);
    gcall(c, DEFAULT3_DTOR, [algorithm, 2])?;
    Ok(())
}

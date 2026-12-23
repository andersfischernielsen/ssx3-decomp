//! Value inputs for the preview camera's legacy algorithm boundary.

use super::{
    build_view_matrix, framed, gcall, rdq, wrf, wrq, Cpu, FpuF32, VuF32, BUILD_OUTPUT_VIEW,
    COMPUTE_ANGLES, DEFAULT3_CTOR, DEFAULT3_DTOR, GET_VIEW, R, V4,
};

use ssx3_game_base::race::camera_base;

const LEGACY_ABI_BYTES: u32 = 0x450;
const ALGORITHM_LOOK: u32 = 0x20;
const ALGORITHM_POSITION: u32 = 0x40;
const OUTPUT_VIEW: u32 = 0x390;
const VIEW_ROTATION: u32 = 0x10;
const W_LANE: u32 = 0x0c;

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
    // The external algorithm methods still require their object and GetView output in RAM.
    framed(c, LEGACY_ABI_BYTES, |c, buffer| {
        snap(c, camera, buffer, inputs)
    })
}

fn snap(c: &mut Cpu, camera: u32, algorithm: u32, inputs: Inputs) -> R<()> {
    gcall(c, DEFAULT3_CTOR, [algorithm])?;
    let (position, look) = match inputs {
        Inputs::Addresses { position, look } => {
            let look = rdq(c, look);
            (rdq(c, position), look)
        }
        Inputs::Values { position, look } => (position, look),
    };
    wrq(c, algorithm + ALGORITHM_LOOK, look);
    wrq(c, algorithm + ALGORITHM_POSITION, position);
    wrf(c, algorithm + ALGORITHM_POSITION + W_LANE, FpuF32::ONE);
    wrf(c, algorithm + ALGORITHM_LOOK + W_LANE, FpuF32::ONE);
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

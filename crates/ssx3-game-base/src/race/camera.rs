//! The race cameras: `GameCamera` (0x4b0 bytes, allocation "GameCamera", one per view) and the
//! chase camera algorithm (`cChaseCameraAlgorithm`, the 0x390-byte layout every chase class
//! shares) (`target/gate/native/n46/fields-GameCamera.md`, `fields-DEFAULT_3.md`).
//!
//! A `GameCamera` embeds a `DEFAULT_3` chase algorithm at `+0xc0` (its methods get
//! `this = cam + 0xc0`): that range is a [`ChaseAlgorithm`] of its own. The collision hint at
//! `+0x480` belongs to the intersection code's hint type, which is still guest; the five
//! cubic splines at `+0x304..+0x340` of the algorithm belong to the spline library.
//! Subclasses larger than 0x390 bytes keep their extra fields after this layout. The vtable
//! words (`GameCamera+0x90`, the algorithm's `+0x10`) stay guest words: virtual calls load
//! their targets through them.

ssx3_ee_rt::guest_struct! {
    /// A view's camera.
    pub struct GameCamera: 0x4b0 {
        0x000 => pub fov: u32,
        0x004 => pub near: u32,
        0x008 => pub far: u32,
        0x00c => pub max_fov: u32,
        0x010 => pub min_near: u32,
        0x014 => pub max_far: u32,
        0x018 => pub view_index: i32,
        0x020 => pub eye: [u32; 4],
        0x030 => pub orientation: [u32; 4],
        0x040 => pub view_matrix: [u32; 16],
        0x080 => pub direction: [u32; 4],
        0x0a0 => pub controller: u32,
        0x0a4 => pub manual_controller: u32,
        0x0a8 => pub chase_controller: u32,
        0x0ac => pub script_controller: u32,
        0x0b0 => pub stream_focus_id: i32,
        0x0b4 => pub stream_ready: i32,
        0x450 => pub shake_type: u32,
        0x454 => pub shake_variance: u32,
        0x458 => pub shaking: i32,
        0x45c => pub shaking_last_frame: i32,
        0x460 => pub last_ground_move: u32,
        0x470 => pub last_ground_normal: [u32; 4],
        0x490 => pub last_safe_position: [u32; 4],
        0x4a0 => pub using_safe_position: i32,
        0x4a4 => pub safe_position_invalid: i32,
    }
    skip [(0x90, 0x4), (0xc0, 0x390), (0x480, 0x10)]
}

ssx3_ee_rt::guest_struct! {
    /// `CameraBase`, the first 0xa0 bytes of every camera. The front end embeds plain ones in
    /// its modules, with the module's own fields right after: a view of one never covers more.
    pub struct CameraBase: 0xa0 {
        0x000 => pub fov: u32,
        0x004 => pub near: u32,
        0x008 => pub far: u32,
        0x00c => pub max_fov: u32,
        0x010 => pub min_near: u32,
        0x014 => pub max_far: u32,
        0x018 => pub view_index: i32,
        0x020 => pub eye: [u32; 4],
        0x030 => pub orientation: [u32; 4],
        0x040 => pub view_matrix: [u32; 16],
        0x080 => pub direction: [u32; 4],
    }
    skip [(0x90, 0x10)]
}

/// Copy the `CameraBase` fields from `$from` to `$to` (a `GameCamera` and a `CameraBase`).
macro_rules! copy_base {
    ($from:expr => $to:expr) => {
        $to.fov = $from.fov;
        $to.near = $from.near;
        $to.far = $from.far;
        $to.max_fov = $from.max_fov;
        $to.min_near = $from.min_near;
        $to.max_far = $from.max_far;
        $to.view_index = $from.view_index;
        $to.eye = $from.eye;
        $to.orientation = $from.orientation;
        $to.view_matrix = $from.view_matrix;
        $to.direction = $from.direction;
    };
}

/// The bytes of `CameraBase` at the start of every camera.
const BASE_LEN: u32 = 0xa0;

/// Change the `CameraBase` part of the camera at `addr`: the typed `GameCamera`'s fields when
/// one lives there, else the 0xa0 base bytes in guest RAM, written back at once. The base
/// methods run on front-end cameras too, which are no `GameCamera`: they never adopt one.
pub fn camera_base<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&mut CameraBase) -> R,
) -> R {
    if c.live_object::<GameCamera>(addr).is_none() {
        return c.with_view::<CameraBase, _>(addr, f);
    }
    // The bytes the camera owns are written back for the load (and taken from it right after).
    let mut base = c.peek_span(addr, BASE_LEN, |c| {
        <CameraBase as ssx3_ee_rt::GuestObject>::load(&mut c.bus, addr)
    });
    let cam = c.live_object::<GameCamera>(addr).expect("checked above");
    copy_base!(cam => base);
    let r = f(&mut base);
    copy_base!(base => cam);
    r
}

/// Read the `CameraBase` part of the camera at `addr` (see [`camera_base`]).
pub fn read_camera_base<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&CameraBase) -> R,
) -> R {
    if c.live_object::<GameCamera>(addr).is_none() {
        return c.read_object::<CameraBase, _>(addr, f);
    }
    // The bytes the camera owns are written back for the load (and taken from it right after).
    let mut base = c.peek_span(addr, BASE_LEN, |c| {
        <CameraBase as ssx3_ee_rt::GuestObject>::load(&mut c.bus, addr)
    });
    let cam = c.live_object::<GameCamera>(addr).expect("checked above");
    copy_base!(cam => base);
    f(&base)
}

impl GameCamera {
    /// The embedded chase algorithm.
    pub const ALGORITHM: u32 = 0xc0;
    /// The collision hint (`tIntHint`), its own typed object (`IntHint`, adopted by the first
    /// ground sweep).
    pub const HINT: u32 = 0x480;
}

ssx3_ee_rt::guest_struct! {
    /// The chase camera algorithm's shared layout.
    pub struct ChaseAlgorithm: 0x390 {
        0x000 => pub fov: u32,
        0x004 => pub near: u32,
        0x008 => pub far: u32,
        0x00c => pub algorithm_type: i32,
        0x020 => pub target_pos: [u32; 4],
        0x030 => pub target: u32,
        0x040 => pub position: [u32; 4],
        0x050 => pub heading: u32,
        0x054 => pub pitch: u32,
        0x058 => pub roll: u32,
        0x060 => pub pose_p: [u32; 4],
        0x070 => pub pose_q: [u32; 4],
        0x080 => pub last_cam_dir: [u32; 4],
        0x090 => pub last_vel_lookahead: [u32; 4],
        0x0a0 => pub last_rider_pos: [u32; 4],
        0x0b0 => pub last_handplant_look: [u32; 4],
        0x0c0 => pub last_rail_move: [u32; 4],
        0x0d0 => pub last_half_pipe_move: [u32; 4],
        0x0e0 => pub last_half_pipe_dist_correction: [u32; 4],
        0x0f0 => pub last_lookahead_skew: [u32; 4],
        0x100 => pub last_horizontal_vel: [u32; 4],
        0x110 => pub half_pipe_inbound_look: [u32; 4],
        0x120 => pub half_pipe_exit_look: [u32; 4],
        0x130 => pub half_pipe_rotator: [u32; 4],
        0x140 => pub half_pipe_new_look: [u32; 4],
        0x150 => pub half_pipe_full_out: [u32; 4],
        0x160 => pub half_pipe_out: [u32; 4],
        0x170 => pub half_pipe_blend_out_last_look: [u32; 4],
        0x180 => pub half_pipe_blend_out_last_target_delta: [u32; 4],
        0x190 => pub last_slow_velocity: [u32; 4],
        0x1a0 => pub slow_cam_enter_look: [u32; 4],
        0x1b0 => pub last_original_vel: [u32; 4],
        0x1c0 => pub last_direction_vel: [u32; 4],
        0x1d0 => pub last_dist: u32,
        0x1d4 => pub last_drop: u32,
        0x1d8 => pub last_pitch: u32,
        0x1dc => pub last_view_scalar: u32,
        0x1e0 => pub seconds_since_handplant: u32,
        0x1e4 => pub last_height: u32,
        0x1e8 => pub extra_boost_dist: u32,
        0x1ec => pub last_boost_warp: u32,
        0x1f0 => pub last_camera_swing: u32,
        0x1f4 => pub air_cam_time_in_air: u32,
        0x1f8 => pub air_spline_scalar: u32,
        0x1fc => pub air_time_scalar: u32,
        0x200 => pub air_cam_max_time: u32,
        0x204 => pub last_crouch_factor: u32,
        0x208 => pub last_target_crouch_factor: u32,
        0x20c => pub last_air_target_delta: u32,
        0x210 => pub last_air_position_delta: u32,
        0x214 => pub view_cam_last_factor: u32,
        0x218 => pub full_air_cam_time_in_air: u32,
        0x21c => pub last_full_air_target_delta: u32,
        0x220 => pub last_full_air_position_delta: u32,
        0x224 => pub air_exit_smoothness: u32,
        0x228 => pub vertical_jump_factor: u32,
        0x22c => pub half_pipe_init_wait: u32,
        0x230 => pub half_pipe_time_to_land: u32,
        0x234 => pub half_pipe_time_in_air: u32,
        0x238 => pub half_pipe_rotator_angle: u32,
        0x23c => pub half_pipe_blend_out_time_left: u32,
        0x240 => pub half_pipe_cross_blend_time: u32,
        0x244 => pub half_pipe_cross_blend_full_time: u32,
        0x248 => pub slow_cam_blend: u32,
        0x24c => pub last_horizontal_move_len: u32,
        0x250 => pub last_enemy_pullback: u32,
        0x254 =>
            /// The shake block: primary next X/Y/Z times, targets, last targets and counters
            /// (`+0x254..+0x284`), the secondary set (`+0x284..+0x2b4`) and the blend-out time
            /// (`+0x2b4`), as raw words.
            pub shake: [u32; 25],
        0x2b8 => pub last_handplant_rise: u32,
        0x2bc => pub steer_time: u32,
        0x2c0 => pub frames_since_handplant: i32,
        0x2c4 => pub air_cam_setup_countdown: i32,
        0x2c8 => pub jiggle_frame_count: i32,
        0x2cc => pub last_air_frame: i32,
        0x2d0 => pub doing_half_pipe_cam: i32,
        0x2d4 => pub airborne_last_frame: i32,
        0x2d8 => pub half_pipe_cam_initialized: i32,
        0x2dc => pub boosting_last_frame: i32,
        0x2e0 => pub applying_air_func: i32,
        0x2e4 => pub hit_ground_since_air_func: i32,
        0x2e8 => pub applying_full_air_func: i32,
        0x2ec => pub shaking_last_frame: i32,
        0x2f0 => pub do_snap: i32,
        0x2f4 => pub setup_boost: u32,
        0x2f8 => pub setup_visual_boost: u32,
        0x2fc => pub setup_target_handplanting: i32,
        0x300 => pub slow_cam_state: i32,
        0x340 => pub pid_input_history: [u32; 5],
        0x354 => pub pid_result_history: [u32; 5],
        0x368 => pub pid_difference: [u32; 5],
        0x37c => pub pid_next_free_index: i32,
        0x380 => pub pid_proportion: u32,
        0x384 => pub pid_error_history: u32,
        0x388 => pub pid_derivative: u32,
    }
    skip [(0x10, 0x4), (0x304, 0x3c)]
}

/// Read the chase algorithm at `addr` (a `cLookAtChaseAlgorithm` or a subclass: the one in the
/// camera at `GameCamera::ALGORITHM`, or one the camera controller allocated).
#[inline]
pub fn read_chase<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&ChaseAlgorithm) -> R,
) -> R {
    c.read_object::<ChaseAlgorithm, R>(addr, f)
}

/// Change the chase algorithm at `addr`.
#[inline]
pub fn with_chase<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&mut ChaseAlgorithm) -> R,
) -> R {
    c.with_view::<ChaseAlgorithm, R>(addr, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cCameraAlgorithm`, the first fields of every camera algorithm: the chase algorithms and
    /// the 0x40-byte basic, manual, editor and script ones.
    pub struct AlgorithmBase: 0x10 {
        0x000 => pub fov: u32,
        0x004 => pub near: u32,
        0x008 => pub far: u32,
        0x00c => pub algorithm_type: i32,
    }
}

/// Change the `cCameraAlgorithm` part of the algorithm at `addr`: the typed `ChaseAlgorithm`'s
/// fields when one lives there, else the 0x10 base bytes in guest RAM, written back at once. The
/// base methods run on algorithms of every class: they never adopt one.
pub fn algorithm_base<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&mut AlgorithmBase) -> R,
) -> R {
    let Some(chase) = c.live_object::<ChaseAlgorithm>(addr) else {
        return c.with_view::<AlgorithmBase, _>(addr, f);
    };
    let mut base = AlgorithmBase {
        fov: chase.fov,
        near: chase.near,
        far: chase.far,
        algorithm_type: chase.algorithm_type,
        // Every byte is named: this copy is never stored.
        raw: Box::new([0; 0x10]),
    };
    let r = f(&mut base);
    let chase = c
        .live_object::<ChaseAlgorithm>(addr)
        .expect("checked above");
    chase.fov = base.fov;
    chase.near = base.near;
    chase.far = base.far;
    chase.algorithm_type = base.algorithm_type;
    r
}

/// Read the `cCameraAlgorithm` part of the algorithm at `addr` (see [`algorithm_base`]).
pub fn read_algorithm_base<R>(
    c: &mut ssx3_ee_rt::Cpu,
    addr: u32,
    f: impl FnOnce(&AlgorithmBase) -> R,
) -> R {
    algorithm_base(c, addr, |b| f(b))
}

impl ChaseAlgorithm {
    /// The five embedded cubic splines (air target, air position, full-air target, full-air
    /// position, half-pipe angle), 12 bytes each.
    pub const SPLINES: u32 = 0x304;
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::GameCamera::check_layout();
        super::ChaseAlgorithm::check_layout();
        super::CameraBase::check_layout();
        super::AlgorithmBase::check_layout();
        assert_eq!(super::GameCamera::SIZE, 0x4b0);
        assert_eq!(super::ChaseAlgorithm::SIZE, 0x390);
    }
}

//! `cRider`, the rider (0xb40 bytes): the virtual base of `Player` (`+0xe10`) and
//! `ComputerRider` (`+0xf50`), and of every rider component that holds a `Rider*`. The typed
//! object is keyed by the rider's own address (the `Rider*` every rider function takes).
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/rider.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only. Left in guest RAM, with their own users:
//!
//! - `0x6c0..0x750`: the `cBeing` vtable and the `cScriptObjRider` base (the script engine's
//!   object, with its own vtables and matrix);
//! - `PlayerIrradiance` (`0x7c0..0x860`, a `tIrradianceInfo`): the existing
//!   [`Irradiance`](crate::lighting::Irradiance) keyed at `rider + 0x7c0`, a typed object of its
//!   own ([`adopt_rider_irradiance`], read and changed with `read_irradiance`/`with_irradiance`);
//!   `CollideIntersectInfo` (`0x9e0`) and `CollideInfo` (`0xa60`, filled by the intersect calls
//!   through pointers); the four intersect caches the rider points to are typed objects of their
//!   own (`hints`);
//! - the bytes the reference does not name (`unk_*`).
//!
//! Accessors go through [`read_rider`] and [`with_rider`]: the typed rider when one lives at the
//! address, else a value loaded from the block for that access (and written straight back), so
//! they agree with code that still reads the block raw.

use ssx3_ee_rt::Cpu;

use crate::lighting::Irradiance;

ssx3_ee_rt::guest_record! {
    /// `sRiderPair`.
    pub struct RiderPair: 0x24 {
        0x000 =>
            /// `mValid` [X] tested as "active" (cRider_checkOpponentCollisions); On Tour IsValid
            pub valid: i32,
        0x004 =>
            /// `IsHuman` [O] tOpponentInfo::IsHuman (bool, a word in retail); [U] cAI_RefreshGroupAI fills it with
            pub is_human: i32,
        0x008 =>
            /// `mDistance` [X] distance to that rider, compared < 1000 (cRider_checkForProximityAction); On Tour XYDist
            pub distance: f32,
        0x00c =>
            /// `mAngle` [X] bearing to that rider; minus the heading, wrapped to +-pi ...
            pub angle: f32,
        0x010 =>
            /// `CollideTick` a tick (cRider_checkOpponentCollisions); On Tour CollideTick
            pub collide_tick: i32,
        0x014 =>
            /// `OverlapTick` a tick (cRider_checkOpponentCollisions); On Tour OverlapTick
            pub overlap_tick: i32,
        0x018 =>
            /// `PunchTick` a tick (cRider_checkOpponentCollisions); On Tour PunchTick
            pub punch_tick: i32,
        0x01c =>
            /// `mAggressive` [X] tested nonzero (cRider_checkForProximityAction); On Tour ShouldTaunt
            pub aggressive: i32,
        0x020 =>
            /// `LastTauntTick` [O] tOpponentInfo::LastTauntTick (after ShouldTaunt = mAggressive, as here); [U] the
            pub last_taunt_tick: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `sRiderChannel`.
    pub struct RiderChannel: 0xc {
        0x000 =>
            /// `cur`
            pub cur: f32,
        0x004 =>
            /// `rate`
            pub rate: f32,
        0x008 =>
            /// `target`
            pub target: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tPathEventNode`.
    pub struct PathEventNode: 0x10 {
        0x000 =>
            /// `Type` [O] tPathEventType
            pub kind: i32,
        0x004 =>
            /// `Arg` [O]
            pub arg: i32,
        0x008 =>
            /// `ParamStart` [O]; [U] the event walks' range start
            pub param_start: f32,
        0x00c =>
            /// `ParamEnd` [O]; [U] the event walks' range end
            pub param_end: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tLegInfo`.
    pub struct LegInfo: 0x30 {
        0x000 =>
            /// `ThighSkelIndex` [O] [P]
            pub thigh_skel_index: i32,
        0x004 =>
            /// `CalfSkelIndex` [O] [P]
            pub calf_skel_index: i32,
        0x008 =>
            /// `FootSkelIndex` [O] [P]; [U] cRider_RenderShadow reads both legs' (unk_8E8 / unk_918) as bone indices
            pub foot_skel_index: i32,
        0x010 =>
            /// `BoardRelativePose` [O]; [U] cRider_updateSkeleton combines it with the board bone for cRider_doLegIK
            pub board_relative_pose: [[f32; 4]; 2],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cRider`, the rider (0xb40 bytes): the virtual base of `Player` (at `+0xe10`) and
    /// `ComputerRider` (at `+0xf50`), keyed by its own address.
    pub struct Rider: 0xb40 {
        0x000 =>
            /// `mRelations` [X] [U] per other rider, by its mAIIndex (cRider_checkOpponentCollisions)
            pub relations: [RiderPair; 6],
        0x0d8 =>
            /// `CheckID` [O] cRiderState::CheckID (+0x80 there, after Opponents); [U] set to -1 just before
            pub check_id: i32,
        0x0dc =>
            /// `mRubberBandBehind` [X] cleared on reset (cRider_initAlways); rubber-band threshold, c.lt.s in ...
            pub rubber_band_behind: f32,
        0x0e0 =>
            /// `mRubberBandAhead` [X] cleared on reset (cRider_initAlways); rubber-band threshold, c.lt.s in ...
            pub rubber_band_ahead: f32,
        0x0e4 =>
            /// `mGlueStrengthLevel` [O] cRiderState::mGlueStrengthLevel (+0x8C there); [U] cComputer_setupWarp: 0 = no warp, ...
            pub glue_strength_level: i32,
        0x0e8 =>
            /// `PrevRanking` [O] cRiderState::PrevRanking (+0x90); [R] cRider_setPreviousRanking / getPreviousRanking ...
            pub prev_ranking: i32,
        0x0ec =>
            /// `RaceRanking` [O] cRiderState::RaceRanking (+0x94, after PrevRanking); [U] copied into PrevRanking; the ...
            pub race_ranking: i32,
        0x0f0 =>
            /// `PissedOff` [O] cRiderState::PissedOff (bool at +0x98 there; a word here: cleared with sw on reset, ...
            pub pissed_off: i32,
        0x0f4 =>
            /// `LastPunchTick` [O] cRiderState::LastPunchTick (+0x9C there); [U] cleared on reset; the shove check stores ...
            pub last_punch_tick: i32,
        0x0f8 =>
            /// `PissedAIIndex` [O] cRiderState::PissedAIIndex (+0xA0 there); [U] set to -1 on reset; indexes the AI's ...
            pub pissed_ai_index: i32,
        0x0fc =>
            /// `PissedOffType` [O] cRiderState::PissedOffType (eBEAggLevel; +0xA4 there, right after PissedAIIndex); [U] ...
            pub pissed_off_type: i32,
        0x100 =>
            /// `ShouldCelebrateAtFinish` [O] cRiderState::ShouldCelebrateAtFinish (+0xA8 there, after
            pub should_celebrate_at_finish: i32,
        0x110 =>
            /// `mPosition` [R] getPosition (cRider_getPosition)
            pub position: [f32; 4],
        0x120 =>
            /// `mRotation` [P] getRotation (unshifted); quaternion, normalised by updateOrientationImplicit
            pub rotation: [f32; 4],
        0x130 =>
            /// `mRootPoseOverridePos` [X] moved by AddEq by the wall-hit displacement (cWipeoutMotion_resolveThrownBoard)
            pub root_pose_override_pos: [f32; 4],
        0x140 =>
            /// `mRootPoseOverrideRot` [O] On Tour's BoardOrientation (tPose {P, Q}) sits where
            pub root_pose_override_rot: [f32; 4],
        0x150 =>
            /// `mUseRootPoseOverride` [X]
            pub use_root_pose_override: i32,
        0x160 =>
            /// `RiderRoot` [O] cRiderState::RiderRoot (+0x100, between BoardOrientation/UseBoardOrientation and ...
            pub rider_root: [[f32; 4]; 4],
        0x1a0 =>
            /// `mMatrix` [P] rows getSide/getFront/getUp (unshifted) + position; built from mRotation/mPosition
            pub matrix: [[f32; 4]; 4],
        0x1e0 =>
            /// `mVelocity` [R] getVelocity (cRider_getVelocity); [P] setVelocity
            pub velocity: [f32; 4],
        0x1f0 =>
            /// `mSlewed` [X] [U] 19 channels, init by cRider_OnStartObjectUse; .cur of [0],[2],[3],[8] read as lean ...
            pub slewed: [RiderChannel; 19],
        0x2d4 =>
            /// `SurfaceFlags` [O] SurfaceFlags (placed by its neighbours); [U] = hit object +0xA ...
            pub surface_flags: u16,
        0x2d8 =>
            /// `mWasFlipped` = 0x320 on reset (cRider_OnStartObjectUse)
            pub was_flipped: i32,
        0x2dc =>
            /// `mSpinRate` [X] cleared on transport (cRider_putAt)
            pub spin_rate: f32,
        0x2e0 =>
            /// `mFlipRate` [X] cleared on transport (cRider_putAt)
            pub flip_rate: f32,
        0x2e4 =>
            /// `TerminalVelocity` 4th arg of cAirPredictor_startLaunchIntoAir after a bounce (cRider_doObjectCollision)
            pub terminal_velocity: f32,
        0x2e8 =>
            /// `mPowerUpBoostTimer` [X] decays each frame (cRider_updateBoost)
            pub power_up_boost_timer: f32,
        0x2ec =>
            /// `mPowerUpTrickTimer` [X]
            pub power_up_trick_timer: f32,
        0x2f0 =>
            /// `mUberTimer` [X]
            pub uber_timer: f32,
        0x2f4 =>
            /// `mUberLevel` [X] a mode: 5, 10, >= 11 tested
            pub uber_level: i32,
        0x2f8 =>
            /// `BoostPowerBar`
            pub boost_power_bar: f32,
        0x2fc =>
            /// `mBoostStrength` [X] scales the mass (cRider_getMass)
            pub boost_strength: f32,
        0x300 =>
            /// `mTimeScale` [X] decay rate for 0x2E8-0x2F8
            pub time_scale: f32,
        0x304 =>
            /// `mBoostMode` [X] 0..3
            pub boost_mode: i32,
        0x308 =>
            /// `mAllowNaturalAir` = 1 (ctor)
            pub allow_natural_air: i32,
        0x30c =>
            /// `mBoostMaxSpeed` [X] = 4000.0 (ctor)
            pub boost_max_speed: f32,
        0x310 =>
            /// `mCheatSteerAlign` [X] = 0.18 (ctor)
            pub cheat_steer_align: f32,
        0x314 =>
            /// `mCheatSpeedLerp` [X] = 0.015 (ctor)
            pub cheat_speed_lerp: f32,
        0x318 =>
            /// `LegIK` [O] LegIK (+0xF38); [U] the blend cRider_updateSkeleton passes to cRider_doLegIK
            pub leg_ik: f32,
        0x31c =>
            /// `ChatterMag` cleared on transport (cRider_putAt); lwc1, compared > 0.0f, scales mGroundNormal ...
            pub chatter_mag: f32,
        0x320 =>
            /// `IsRidingFakie` copied into mWasFlipped (cRider_OnStartObjectUse)
            pub is_riding_fakie: i32,
        0x324 =>
            /// `IsGoofyStance` [X] = cBECharacterInterface_getIsGoofyFoot(interface 2, mAIIndex) (cRider_initAlways)
            pub is_goofy_stance: i32,
        0x328 =>
            /// `RailslideMode` [X] landing state 1..4 from the board-vs-ground angle (cRider_checkRailBoardCollisions); ...
            pub railslide_mode: i32,
        0x32c =>
            /// `HandplantMode` cleared on transport (cRider_putAt)
            pub handplant_mode: i32,
        0x330 =>
            /// `PressMode` [X] landing kind: 0 handler path, 1 anim 0x1A, else anim 0x22 ...
            pub press_mode: i32,
        0x340 =>
            /// `PunchVect` [X] zeroed on transport; dot with the direction to another rider must be > 0 to shove ...
            pub punch_vect: [f32; 4],
        0x350 =>
            /// `PunchStrength` [X] shove-strength factor (cRider_checkOpponentCollisions)
            pub punch_strength: f32,
        0x354 =>
            /// `ReactionEventTick` [X] = -1 on transport (cRider_putAt)
            pub reaction_event_tick: i32,
        0x358 =>
            /// `ReactionEventType` [X] cleared on transport (cRider_putAt)
            pub reaction_event_type: i32,
        0x35c =>
            /// `ProximityActionDelay` cleared on transport (cRider_putAt); += 1/60 per frame, compared < 1.0f ...
            pub proximity_action_delay: f32,
        0x360 =>
            /// `JumpHeldSec` [O] cRiderState::JumpHeldSec (+0xF70, after ProximityActionDelay); [U] ...
            pub jump_held_sec: f32,
        0x364 =>
            /// `mAnimFilter` [U] cRider_loadRider stores one bit per character (1, 4, 0x20, ...;
            pub anim_filter: u32,
        0x370 =>
            /// `mGroundNormal` [P] getGroundNormal, preview 0x350 (+0x20 assumed); slope = atan2(|xy|, z) in ...
            pub ground_normal: [f32; 4],
        0x380 =>
            /// `LastGroundNormal` [O] LastGroundNormal; [U] copy of mGroundNormal taken before the ground probe ...
            pub last_ground_normal: [f32; 4],
        0x390 =>
            /// `DampGroundNormal` [O] DampGroundNormal; [U] reference axis for lean rotation: Cross/Dot with the bone side ...
            pub damp_ground_normal: [f32; 4],
        0x3a0 =>
            /// `mGroundForward` [X] Normalize(front minus its mGroundNormal component) (cRider_SetNISGroundVectors)
            pub ground_forward: [f32; 4],
        0x3b0 =>
            /// `mGroundSide` [X] Cross(mGroundNormal, unk_3A0); scaled by lean (doLeanPoseAdjust, ...
            pub ground_side: [f32; 4],
        0x3c0 =>
            /// `HalfPipeNormal` [O] cRiderState::HalfPipeNormal (+0xFD0, between DigDir = mGroundSide and GroundVelocity); ...
            pub half_pipe_normal: [f32; 4],
        0x3d0 =>
            /// `GroundVelocity` [O] GroundVelocity (after HalfPipeNormal); [U] hit.v20, or t4vect_Zero on a miss ...
            pub ground_velocity: [f32; 4],
        0x3e0 =>
            /// `mImpulse` [X] damped by 0.98 per frame (cRider_updateSplit3)
            pub impulse: [f32; 4],
        0x3f0 =>
            /// `mImpactAccum` [X]
            pub impact_accum: f32,
        0x3f4 =>
            /// `mImpactAccum2` [X]
            pub impact_accum2: f32,
        0x3fc =>
            /// `InTunnel` [O] (On Tour bool, +0x100C there) [U] set/isInTunnel; RiderInTunnelFunc sets it
            pub in_tunnel: i32,
        0x400 =>
            /// `mBoundsMin` [X] with 0x410: box tested against the view (cRider_renderClip)
            pub bounds_min: [f32; 4],
        0x410 =>
            /// `mBoundsMax` [X]
            pub bounds_max: [f32; 4],
        0x420 =>
            /// `mBoundSphere` [X] tested by the VU0 frustum program
            pub bound_sphere: [f32; 4],
        0x430 =>
            /// `mGroundPolyId` [X] built as 0xFFFFFFFF with lui/ori (unsigned) in the ctor and cRider_SetNISGroundVectors
            pub ground_poly_id: u32,
        0x434 =>
            /// `mGroundMaterial` [X]
            pub ground_material: i32,
        0x438 =>
            /// `mSurfaceType` [X] ground material from the hit, -1 mapped to 0 (cRider_SetNISGroundVectors)
            pub surface_type: i32,
        0x450 =>
            /// `TestSurfaceType` [O] cRiderState::TestSurfaceType (+0x1060, just before SnowOffset as
            pub test_surface_type: i32,
        0x454 =>
            /// `SnowOffset` Dot(probe - hit.pos, normal): height above ground (cRider_SetNISGroundVectors)
            pub snow_offset: f32,
        0x460 =>
            /// `mGroundContactPoint` [X] [U] ground hit position (cRider_SetNISGroundVectors)
            pub ground_contact_point: [f32; 4],
        0x470 =>
            /// `mFinishTime` [P] preview 0x440 (+0x30): <0 racing, >=0 seconds past the line (isPastFinishLine)
            pub finish_time: f32,
        0x474 =>
            /// `mStartTick` [P] getStartTick, preview 0x444 (+0x30)
            pub start_tick: i32,
        0x478 =>
            /// `mFinishTick` [P] getFinishTick, preview 0x448 (+0x30); = now + mPenaltyTicks (cRider_doFinishEvent)
            pub finish_tick: i32,
        0x47c =>
            /// `mPenaltyTicks` [P] getPenaltyTicks, preview 0x44C (+0x30)
            pub penalty_ticks: i32,
        0x480 =>
            /// `mDidNotFinish` [P] getDidNotFinish, preview 0x450 (+0x30); set by cRider_quitEvent
            pub did_not_finish: i32,
        0x484 =>
            /// `mEndOfTheWorldTimer` [O] cRiderState::mEndOfTheWorldTimer (+0x1094, after isDidNotFinish); [U] ...
            pub end_of_the_world_timer: i32,
        0x490 =>
            /// `PathPos` [O] cRiderState::PathPos (+0x10A0); [U] the nearest AI-path point: cPath_intersectPath1's ...
            pub path_pos: [f32; 4],
        0x4a0 =>
            /// `IntersectPos` [O] cRiderState::IntersectPos (+0x10B0); [U] the look-ahead path point ...
            pub intersect_pos: [f32; 4],
        0x4b0 =>
            /// `AimTargetPos` [O] cRiderState::AimTargetPos (+0x10C0); [U] cRider_setAimTarget writes it (On Tour ...
            pub aim_target_pos: [f32; 4],
        0x4c0 =>
            /// `PrevPathParam` [O] (+0x10D0); [U] cRider_updateAIPath: PrevPathParam = PathParam first (On Tour: lwc1 ...
            pub prev_path_param: f32,
        0x4c4 =>
            /// `PathParam` [O] (+0x10D4); [U] the AI-path position returned by cPath_intersectPath1 ...
            pub path_param: f32,
        0x4c8 =>
            /// `PathDistXY` [O] (+0x10D8); [U] cPath_intersectPath1's distance output; > 500 starts a path switch ...
            pub path_dist_xy: f32,
        0x4cc =>
            /// `PathHeading` [O] (+0x10DC); [U] atan2 of IntersectPos - PathPos (cRider_updateAIPath; On Tour fATan2 -> ...
            pub path_heading: f32,
        0x4d0 =>
            /// `mDistToFinish` [X]
            pub dist_to_finish: f32,
        0x4d4 =>
            /// `MinDistanceLeft` [O] cRiderState::MinDistanceLeft (+0x10E4, after DistanceLeft = mDistToFinish); [U] the ...
            pub min_distance_left: f32,
        0x4d8 =>
            /// `TotalPathDistance` [O] (+0x10E8); [R] cRider_getTotalPathDistance / cRider_setTotalPathDistance (On Tour ...
            pub total_path_distance: f32,
        0x4dc =>
            /// `PathEventsCur` [O] (+0x10EC, tPathEventNode[12]); [U] cRider_checkTrackPathEvents has the path's ...
            pub path_events_cur: [PathEventNode; 12],
        0x59c =>
            /// `NumPathEventsCur` [O] NumPathEventsCur, PathEventsCur's count (max 12); [U] set by ...
            pub num_path_events_cur: i32,
        0x5a0 =>
            /// `ConsecutiveAirFrames` cleared on reset (cRider_initAlways)
            pub consecutive_air_frames: i32,
        0x5a4 =>
            /// `VerticalJump` cleared on reset (cRider_initAlways); [U] read with lwc1 (cRider_getVerticalJump)
            pub vertical_jump: f32,
        0x5a8 =>
            /// `DidPop` cleared on reset (cRider_initAlways); [O] cCameraTarget::didPop returns it (bool)
            pub did_pop: i32,
        0x5ac =>
            /// `RidingFlexRail` cleared on reset (cRider_initAlways); [O] isRidingFlexRail returns it (bool)
            pub riding_flex_rail: i32,
        0x5b0 =>
            /// `DangerLevel`
            pub danger_level: i32,
        0x5b4 =>
            /// `mSmoothedHeading` [X] smoothed slope angle (cRider_updateSplit12)
            pub smoothed_heading: f32,
        0x5b8 =>
            /// `mVisitedIds` [X] [U] the instance ids of the last static-object hits, ended by
            pub visited_ids: [u32; 64],
        0x750 =>
            /// `mAudioBraking` [P] getAudioBraking_0_to_1 (bracketed +0x40); cRider_SetNISGroundVectors also writes it as ...
            pub audio_braking: f32,
        0x754 =>
            /// `mAudioEdging` [P] getAudioEdging_0_to_1
            pub audio_edging: f32,
        0x758 =>
            /// `mAudioPressure` [P] getAudioPressure_0_to_1
            pub audio_pressure: f32,
        0x75c =>
            /// `mAudioSpeed` [P] getAudioSpeed_0_to_1
            pub audio_speed: f32,
        0x760 =>
            /// `LastMotionType` [O] (On Tour cRider, the same order); [U] [0] = cRider_getMotionState(rider) when it
            pub last_motion_type: [i32; 2],
        0x768 =>
            /// `LastSnowType` [O]; [U] [0] the surface sound id from cSSXAudio_Surface (HandleAIGlide / HandleGlide),
            pub last_snow_type: [i32; 2],
        0x770 =>
            /// `LastLandSpeed` fed to curve cSSXAudio_landVolumeCurve for the sound volume (cSSXAudio_Land)
            pub last_land_speed: f32,
        0x774 =>
            /// `mWipeoutSlideHandle` [P] GetWipeoutSlideHandle (bracketed +0x40)
            pub wipeout_slide_handle: i32,
        0x778 =>
            /// `mWipeoutTumbleHandle` [P] GetWipeoutTumbleHandle
            pub wipeout_tumble_handle: i32,
        0x77c =>
            /// `mRiderHandler` [P] getRiderHandler (bracketed +0x40)
            pub rider_handler: u32,
        0x780 =>
            /// `mAnimModel` [P] getAnimModel (seen); passed to cAnimModel_addModelPartLOD
            pub anim_model: u32,
        0x784 =>
            /// `mRiderAnim` [P] getRiderAnim (seen)
            pub rider_anim: u32,
        0x788 =>
            /// `mAirPredictor` [P] getAirPredictor (seen); passed to cAirPredictor_startLaunchIntoAir
            pub air_predictor: u32,
        0x78c =>
            /// `mFocusBox` [O]; [P] getFocusBox (seen); set by cRider_addFocusBox
            pub focus_box: u32,
        0x790 =>
            /// `mMetrix` [P] getMetrix (seen); set by cRider_addRiderMetrix
            pub metrix: u32,
        0x794 =>
            /// `ActiveLights` cleared as 0x20 bytes (cRider_flushActiveLights)
            pub active_lights: [u32; 8],
        0x860 =>
            /// `mOverlapList` [O] cRider::OverlapList (cOverlapList*); [R] ctor: new ("OverlapList")
            pub overlap_list: u32,
        0x864 =>
            /// `mLineHint` [O] cRider::LineHint (tIntHint*); [R] ctor: cMemMan_alloc(0x10, "Line Intersect Hint")
            pub line_hint: u32,
        0x868 =>
            /// `mWallHint` [O] cRider::WallHint (tIntHint*); [R] ctor: cMemMan_alloc(0x10, "Wall Intersect Hint")
            pub wall_hint: u32,
        0x86c =>
            /// `mAIIndex` [R] getAIIndex (cRider_getAIIndex); also the character/stat lookup index
            pub ai_index: i32,
        0x870 =>
            /// `mViewIndex` [P] getViewIndex (bracketed +0x114); < 2 = has a split-screen view
            pub view_index: i32,
        0x874 =>
            /// `mIsHuman` [R] isHuman (cRider_isHuman, no normalisation: a 4-byte bool); isComputer = !it
            pub is_human: i32,
        0x878 =>
            /// `mIsActor` [P] isActor (bracketed +0x114)
            pub is_actor: i32,
        0x87c =>
            /// `mIsLocal` [P] isLocal (bracketed +0x114)
            pub is_local: i32,
        0x880 =>
            /// `mLoadStep` [X] init state; kLoadStepDone (7) = initialised (cRider_initOnce)
            pub load_step: i32,
        0x884 =>
            /// `mRenderFlag` [P] getRenderFlag (bracketed +0x114)
            pub render_flag: i32,
        0x888 =>
            /// `mSafeRenderTick` [P] getSafeRenderTick (bracketed +0x114); kSafeRenderTickUnset (-1) = unset
            pub safe_render_tick: i32,
        0x88c =>
            /// `mAttachedEmitterFX` [X] object with its vptr at +0xA4
            pub attached_emitter_fx: u32,
        0x890 =>
            /// `mBoltOnFX` [R] the ctor's new "cBoltOnFXInterface" (vptr at +0xC4)
            pub bolt_on_fx: u32,
        0x894 =>
            /// `mLoadList` [X] anim name table; two different views in cRider_addPartModelsToLoadList / ...
            pub load_list: u32,
        0x898 =>
            /// `mLOD` [U] 0-2 from camera distance (cRider_updateLOD)
            pub lod: i32,
        0x89c =>
            /// `mBoneHips` [X] index into mAnimModel's 0x20-byte transform array
            pub bone_hips: i32,
        0x8a0 =>
            /// `mBoneBoardRoot` [X] same array
            pub bone_board_root: i32,
        0x8a4 =>
            /// `mBoneBoardChild` [X] second bone index into mAnimModel localPos/localRot/bones, like unk_8A0 ...
            pub bone_board_child: i32,
        0x8a8 =>
            /// `mBoneHead` [X] bone index into mAnimModel+0x30 (0x40-byte matrices, row 3 = position) ...
            pub bone_head: i32,
        0x8b0 =>
            /// `LHandSkelIndex` [O] cRider::LHandSkelIndex (+0x1460; On Tour's Head, MidSpine, LHand, LForearm,
            pub l_hand_skel_index: i32,
        0x8b8 =>
            /// `RHandSkelIndex` [O] cRider::RHandSkelIndex (+0x1468); [U] the other hand, same users as
            pub r_hand_skel_index: i32,
        0x8c0 =>
            /// `mUpperBodyBoneMask` [X] 64-bit; copied to mRiderAnim+0x20 before each cRiderAnimBase_play,
            pub upper_body_bone_mask: u64,
        0x8c8 =>
            /// `GraftFromUpperSpine` [O] cRider::GraftFromUpperSpine (unsigned long long, +0x1478, between
            pub graft_from_upper_spine: u64,
        0x8d0 =>
            /// `mHeadBoneMask` [X] 64-bit; same use for the wide-glance anims
            pub head_bone_mask: u64,
        0x8e0 =>
            /// `RightLeg` [O] cRider::RightLeg (+0x1490); [P] assert "RightLeg.FootSkelIndex >= 0"; [U] ...
            pub right_leg: LegInfo,
        0x910 =>
            /// `LeftLeg` [O] cRider::LeftLeg (+0x14C0); [P] assert "LeftLeg.FootSkelIndex >= 0"; [U] ...
            pub left_leg: LegInfo,
        0x9d0 =>
            /// `mModelOffset` [X] reset to t4vect_Zero each frame
            pub model_offset: [f32; 4],
        0xaa0 =>
            /// `mSphereTree` [P] getSphereTree (seen); [O] cRider::SphereTree (cRiderSphereTree*); [U] the motions set ...
            pub sphere_tree: u32,
        0xaa4 =>
            /// `mShadowRendered` [U] the shadow texture was rendered this frame (name ours): cRider_RenderShadow
            pub shadow_rendered: i32,
        0xaa8 =>
            /// `mShadow` [P] getShadow (seen); drawn by cRider_RenderShadow
            pub shadow: u32,
        0xaac =>
            /// `PatchUV` [O]; [U] cRider_getPatchUV returns its address; the hit's u / v (cRider_SetNISGroundVectors,
            pub patch_uv: [f32; 2],
        0xab4 =>
            /// `TrackPath` [R] cRider_getTrackPath returns it; [O] cRider::TrackPath (On Tour: TrackPath,
            pub track_path: u32,
        0xab8 =>
            /// `AIPath` [R] cRider_getAIPath returns it; [O] cRider::AIPath (getAIPath -> cAIPath*);
            pub ai_path: u32,
        0xabc =>
            /// `mAIPathHint` [O] cRider::AIPathIntersect (tPathIntersectInfo*, after AIPath); [R] ctor: ...
            pub ai_path_hint: u32,
        0xac0 =>
            /// `mTrackPathHint` [O] cRider::TrackPathIntersect (tPathIntersectInfo*); [R] ctor: cMemMan_alloc(0x20, "Track ...
            pub track_path_hint: u32,
        0xac4 =>
            /// `mIsInNIS` [P] IsInNIS (seen); most updates are skipped while set
            pub is_in_nis: i32,
        0xac8 =>
            /// `mHasTriggeredSpeechEvents` set when an anim event fires
            pub has_triggered_speech_events: i32,
        0xad0 =>
            /// `mHiddenNIS`
            pub hidden_nis: i32,
        0xae0 =>
            /// `mScriptCurrPosOffset` start position (w = 1), zeroed in the ctor (cRider_OnStartObjectUse)
            pub script_curr_pos_offset: [f32; 4],
        0xaf0 =>
            /// `mScriptCurrRotX` start angle, degrees * pi/180 (cRider_OnStartObjectUse)
            pub script_curr_rot_x: f32,
        0xaf4 =>
            /// `mScriptCurrRotY` start angle, degrees * pi/180 (cRider_OnStartObjectUse)
            pub script_curr_rot_y: f32,
        0xaf8 =>
            /// `mScriptCurrRotZ` start angle, degrees * pi/180 (cRider_OnStartObjectUse)
            pub script_curr_rot_z: f32,
        0xafc =>
            /// `mNISShowBoardVisualFX`
            pub nis_show_board_visual_fx: i32,
        0xb00 =>
            /// `mOnGroundNIS`
            pub on_ground_nis: i32,
        0xb04 =>
            /// `mLastSpeed` speed (cRider_SetNISGroundVectors), 0.0f (cRider_OnStartObjectUse)
            pub last_speed: f32,
        0xb08 =>
            /// `mSoundHandles` sound ids, -1 = none (cRider_OnEndObjectUse)
            pub sound_handles: [i32; 4],
        0xb18 =>
            /// `mIsOnScreen` [P] IsRiderOnScreen, preview 0x9F8 (+0x120 assumed); [U] frustum test result ...
            pub is_on_screen: i32,
        0xb1c =>
            /// `mUpdateMinAnimOnly`
            pub update_min_anim_only: i32,
        0xb20 =>
            /// `mWipeoutRecoveryMode` = 1 (ctor); eWipeoutRecoveryMode
            pub wipeout_recovery_mode: i32,
        0xb24 =>
            /// `mBoostMeterStart` [X]
            pub boost_meter_start: f32,
        0xb28 =>
            /// `mBoostSourceMask` [X] = 31 (ctor)
            pub boost_source_mask: i32,
        0xb2c =>
            /// `mUberFlags` [X]
            pub uber_flags: i32,
        0xb30 =>
            /// `mStartHandicap` [X] = 0 (ctor)
            pub start_handicap: i32,
        0xb34 =>
            /// `mStatsIndex` [X] stat column for cBEStatInterface_getCollisionAttrib
            pub stats_index: i32,
    }
    partial: true
}

/// Read the rider at `rider`.
#[inline]
pub fn read_rider<R>(c: &mut Cpu, rider: u32, f: impl FnOnce(&Rider) -> R) -> R {
    c.read_object::<Rider, R>(rider, f)
}

/// Change the rider at `rider`.
#[inline]
pub fn with_rider<R>(c: &mut Cpu, rider: u32, f: impl FnOnce(&mut Rider) -> R) -> R {
    c.with_view::<Rider, R>(rider, f)
}

/// Lend the rider at `rider` to raw code that reads or writes it through a pointer into it
/// (`f`, e.g. a memory clear of `active_lights`): see [`Cpu::lend_object`].
#[inline]
pub fn lend_rider<R>(c: &mut Cpu, rider: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
    c.lend_object::<Rider, R>(rider, f)
}

/// `cRider::PlayerIrradiance` (a `tIrradianceInfo`, 0xa0 bytes): where the rider's irradiance
/// set sits in the rider.
pub const PLAYER_IRRADIANCE: u32 = 0x7c0;

/// Adopt the irradiance set of the rider at `rider` as a typed object (the rider is built).
pub fn adopt_rider_irradiance(c: &mut Cpu, rider: u32) {
    c.object::<Irradiance>(rider.wrapping_add(PLAYER_IRRADIANCE));
}

/// Release the irradiance set of the rider at `rider` (the guest block holds its values).
pub fn release_rider_irradiance(c: &mut Cpu, rider: u32) {
    c.release_object(rider.wrapping_add(PLAYER_IRRADIANCE));
}

impl Rider {
    /// Where the rider sits in a `Player`.
    pub const IN_PLAYER: u32 = 0xe10;
    /// Where the rider sits in a `ComputerRider` (and a `ComputerActorRider`).
    pub const IN_COMPUTER: u32 = 0xf50;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::{read_irradiance, with_irradiance};

    #[test]
    fn layout() {
        super::Rider::check_layout();
        assert_eq!(super::Rider::SIZE, 0xb40);
    }

    /// No field of the rider covers the irradiance set.
    #[test]
    fn no_field_covers_the_irradiance() {
        let (lo, hi) = (
            PLAYER_IRRADIANCE as usize,
            (PLAYER_IRRADIANCE + Irradiance::SIZE) as usize,
        );
        for f in Rider::FIELDS {
            assert!(
                !(f.1 < hi && lo < f.1 + f.2),
                "{} [{:#x},{:#x}) covers the irradiance",
                f.0,
                f.1,
                f.1 + f.2
            );
        }
        assert!(hi <= Rider::SIZE as usize);
    }

    #[test]
    fn the_irradiance_adopts_and_releases_at_the_rider() {
        const R: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        c.bus.write32(R + PLAYER_IRRADIANCE + 4, 0x3f80_0000);
        adopt_rider_irradiance(&mut c, R);
        assert!(c.live_object::<Irradiance>(R + PLAYER_IRRADIANCE).is_some());
        with_irradiance(&mut c, R + PLAYER_IRRADIANCE, |i| i.vectors[9][3] = 2.0);
        let (a, b) = read_irradiance(&mut c, R + PLAYER_IRRADIANCE, |i| {
            (i.vectors[0][1], i.vectors[9][3])
        });
        assert_eq!((a, b), (1.0, 2.0));
        release_rider_irradiance(&mut c, R);
        assert!(c.live_object::<Irradiance>(R + PLAYER_IRRADIANCE).is_none());
        assert_eq!(
            c.bus.read32(R + PLAYER_IRRADIANCE + 0x90 + 12),
            2.0f32.to_bits()
        );
    }
}

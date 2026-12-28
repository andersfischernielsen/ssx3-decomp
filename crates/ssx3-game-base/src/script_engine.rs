//! `cSSXScriptEngine` (0xa50, tag "ScriptEngine", the word at `gp-0x84c`) and the objects it
//! embeds, as typed state (`docs/plans/typed-state.md`, issue #407): the play requests, the script
//! data banks, the video engine, the data manager, the two camera managers, the event object, the
//! two bank managers, and the script cameras (`cScriptObjCamera`, tag "ScriptObjCam", separate
//! 0x80 blocks).
//!
//! Layout (`../devvydont-ssx3/include/scripter/ssxscriptengine.h`, `bxscriptengine.h`,
//! `scriptdatabaseobject.h`): cBXScriptEngine at 0x000 (cScriptDatabaseObject 0x000-0x2a7, its
//! vptr 0x2a8, the cInSeqComm vptr 0x2ac, then the database, cInSeq and the 16 requests at 0x2c0),
//! cVidEngine at 0x500 (vptr 0x518), cDataManager at 0x51c (vptr 0x528), then the engine's own
//! members from 0x52c. Each embedded object below is its own typed object at its own address
//! (`engine + offset`); [`ScriptEngine`] names none of their bytes.
//!
//! | object | at | type |
//! |---|---|---|
//! | the engine's own fields | 0x000 | [`ScriptEngine`] (partial) |
//! | `mScriptRequests[i]` | 0x2c0 + 0x24 i | [`ScriptRequest`], [`request_at`] |
//! | `cVidEngine` | 0x500 | [`VidEngine`] |
//! | `cDataManager` | 0x51c | [`DataManager`] |
//! | `mScriptDataBanks[i]` | 0x628 + 0x10 i | [`ScriptBankInfo`], [`bank_slot_at`] |
//! | `mObjectCameraManager[i]` | 0x6d0, 0x7f0 | [`ScriptObjCamMgr`] (partial) |
//! | `mObjectEvent` | 0x92c | [`ScriptObjEvent`] (partial) |
//! | `mAnimationBankManager`, `mSoundBankManager` | 0xa28, 0xa38 | [`BankManager`] (partial) |
//!
//! Requests and bank slots are one object each because their addresses escape: `GetProcess` /
//! `AllocProcess` return them, the InSeq instances keep them as user data, `CLEAR_SLOT` and
//! `LaunchPendingProcess` take them.
//!
//! What stays guest: the vptrs (0x2a8, 0x2ac, 0x518, 0x528, the sub-objects' own), the
//! cScriptObject headers (type, id, in-use, vptr: the generic `ScriptObj_*` code runs on riders,
//! transitions and cameras alike), the cScriptEntity parts and the nine `cScriptEntityCamera`s of
//! each camera manager (generic entity code; `entity_database` and the InSeq channels point at
//! them), the whole `cScriptObjGS` at 0x910, each camera manager's `mFocusBox` (+0x100: FocusMan
//! keeps its address and reads it as 16 bytes) and the padding.
//!
//! Old Rust names: `ScriptEngine_*Process*` = the request table, `ScriptMovie_*` = cVidEngine,
//! `DataInstanceMan_*` = cDataManager, `ScriptViewObj_*` = cScriptObjCameraManager,
//! `ScriptAudioObj_*` = cScriptObjEvent, `ScriptBinding_*`/`ScriptCamBinding_*` =
//! cScriptEntity/cScriptEntityCamera, `ScriptAnimBankMan_*`/`ScriptSoundBankMan_*` = the bank
//! managers; `APP_UI_ACTIVE` (main) is `VidEngine::is_playing`, `GP_UI_MAN` (dirtysock) the
//! engine pointer.
//!
//! Creators: `ScriptEngine_ctor` (0x277f20) adopts the engine at its first statement, then the
//! requests and bank slots ([`adopt_slots`]); each member constructor adopts its own object. A
//! script camera is adopted by `ScriptObjCam_ctor` (0x27d5e8). The free writes the views back and
//! drops them. Readers are keyed by address: the typed object when one lives there, else the
//! guest words; they never adopt.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;

/// The engine pointer's word is `gp - GP_SCRIPT_ENGINE` (`cSSXScriptEngine::mpScriptEngine`).
pub const GP_SCRIPT_ENGINE: u32 = 0x84c;

/// The play requests (`mScriptRequests`).
pub const REQUEST_COUNT: u32 = 16;

/// The script data banks (`mScriptDataBanks`).
pub const BANK_SLOT_COUNT: u32 = 10;

ssx3_ee_rt::guest_record! {
    /// `tScriptEntityRecord`: one entity the engine knows.
    pub struct ScriptEntityRecord: 0x14 {
        0x00 =>
            /// `pEntity` (`cScriptEntity*`).
            pub entity: u32,
        0x04 =>
            /// `objID`.
            pub obj_id: i32,
        0x08 =>
            /// `playerID`.
            pub player_id: i32,
        0x0c =>
            /// `relation`: `eScriptEntityRelation` (1 in use).
            pub relation: i32,
        0x10 =>
            /// `reservedPlayerID`.
            pub reserved_player_id: i32,
    }
}

impl ScriptEntityRecord {
    /// A record from its five words (every byte of it is named).
    pub fn new(
        entity: u32,
        obj_id: i32,
        player_id: i32,
        relation: i32,
        reserved_player_id: i32,
    ) -> Self {
        let mut r = <Self as ssx3_ee_rt::guest_struct::GuestField>::from_le(&[0; 0x14]);
        (r.entity, r.obj_id, r.player_id, r.relation) = (entity, obj_id, player_id, relation);
        r.reserved_player_id = reserved_player_id;
        r
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cSSXScriptEngine`: the fields the engine owns itself. The embedded objects, the vptrs and
    /// the padding stay out (module docs).
    pub struct ScriptEngine: 0xa50 {
        0x000 =>
            /// `mpObjectDatabase` (`cScriptObject*`).
            pub object_database: [u32; 20],
        0x050 =>
            /// `mEntityDatabase`.
            pub entity_database: [ScriptEntityRecord; 30],
        0x2b0 =>
            /// `mpScriptDatabase` (`tBXScriptState*`, 8 bytes each).
            pub script_database: u32,
        0x2b4 =>
            /// `mScriptDatabaseSize`.
            pub script_database_size: i32,
        0x2b8 =>
            /// `mpInSeq` (`cInSeq*`).
            pub in_seq: u32,
        0x2bc =>
            /// `mpInSeqHeap`: the InSeq heap's buffer.
            pub in_seq_heap: u32,
        0x52c =>
            /// `mpMasterTableHeader`.
            pub master_table_header: u32,
        0x530 =>
            /// `mpMasterTable`: header + 4, 0xc-byte records.
            pub master_table: u32,
        0x534 =>
            /// `mpMasterTableDebug`.
            pub master_table_debug: u32,
        0x538 =>
            /// `mFilterTableAsyncHandle`.
            pub filter_table_async_handle: u32,
        0x53c =>
            /// `mpFilterTableHeader`.
            pub filter_table_header: u32,
        0x540 =>
            /// `mpCategoryFilterTable`: header + 4.
            pub category_filter_table: u32,
        0x544 =>
            /// `mpSetupInfoHeap`: 10 x 0x14.
            pub setup_info_heap: u32,
        0x548 =>
            /// `mpSetupInfoUnused`: the free list (next at +0x10).
            pub setup_info_unused: u32,
        0x54c =>
            /// `mpNISLists` (`tNISList[2]`, 0xcc each).
            pub nis_lists: u32,
        0x550 =>
            /// `mPlayingNISList`: `eNISList`, 2 for none.
            pub playing_nis_list: i32,
        0x554 =>
            /// `mNumFramesNoSkip`.
            pub num_frames_no_skip: i32,
        0x558 =>
            /// `mpAnchorTableDB`, by world section.
            pub anchor_table_db: [u32; 50],
        0x620 =>
            /// `mNumAsyncs`: async loads in flight.
            pub num_asyncs: i32,
        0x624 =>
            /// `mpIdleLists` (`tNISList[2]`).
            pub idle_lists: u32,
        0xa48 =>
            /// `mCurrAttachingBankNum`: 10 for none.
            pub curr_attaching_bank_num: i32,
    }
    partial: true
}

impl ScriptEngine {
    /// The cInSeqComm sub-object (its vptr): the comm interface handed to `cInSeq`.
    pub const COMM: u32 = 0x2ac;
    /// `mScriptRequests[0]`.
    pub const REQUESTS: u32 = 0x2c0;
    /// The cVidEngine base.
    pub const VID_ENGINE: u32 = 0x500;
    /// The cDataManager base.
    pub const DATA_MANAGER: u32 = 0x51c;
    /// `mScriptDataBanks[0]`.
    pub const BANK_SLOTS: u32 = 0x628;
    /// `mObjectCameraManager[0..2]`.
    pub const CAM_MGR: [u32; 2] = [0x6d0, 0x7f0];
    /// `mObjectGameState` (`cScriptObjGS`, raw).
    pub const OBJ_GS: u32 = 0x910;
    /// The cScriptObject part of `mObjectGameState`.
    pub const OBJ_GS_OBJECT: u32 = 0x91c;
    /// `mObjectEvent`.
    pub const OBJ_EVENT: u32 = 0x92c;
    /// The cScriptObject part of `mObjectEvent`.
    pub const OBJ_EVENT_OBJECT: u32 = 0x938;
    /// `mAnimationBankManager`.
    pub const ANIM_BANKS: u32 = 0xa28;
    /// `mSoundBankManager`.
    pub const SOUND_BANKS: u32 = 0xa38;
}

ssx3_ee_rt::guest_struct! {
    /// `tScriptRequestInfo`: one play request. Its handle is its index.
    pub struct ScriptRequest: 0x24 {
        0x00 =>
            /// `pPlayer` (`cScriptPlayerMain*`).
            pub player: u32,
        0x04 =>
            /// `state`: `eScriptRequestState` (0 invalid .. 7 reset).
            pub state: i32,
        0x08 =>
            /// `data.animFields.animScriptIndex`.
            pub data: i32,
        0x0c =>
            /// `pUserData`.
            pub user_data: u32,
        0x10 =>
            /// `purgeAfterPlay`.
            pub purge_after_play: i16,
        0x12 =>
            /// `loadPending`.
            pub load_pending: i16,
        0x14 =>
            /// `loadingScriptIndex`.
            pub loading_script_index: i32,
        0x18 =>
            /// `playSpeedRequest`.
            pub play_speed_request: f32,
        0x1c =>
            /// `requestHandle`.
            pub request_handle: i32,
        0x20 =>
            /// `requestType`: `eScriptRequestType` (0 unused, 1 animation).
            pub request_type: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tSSXScriptBankInfo`: one script data bank.
    pub struct ScriptBankInfo: 0x10 {
        0x0 =>
            /// `dataBankHandle` (`tDataInstanceInfo*`): the cDataManager attach handle.
            pub attach_handle: u32,
        0x4 =>
            /// `dataIdentifier`: the bank's key, -1 when clear.
            pub data_identifier: i32,
        0x8 =>
            /// `asyncHandle`: the async file.
            pub async_handle: u32,
        0xc =>
            /// `dynamicMem`: 1 when the engine allocated the data.
            pub dynamic_mem: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cVidEngine` (engine + 0x500). The vptr (+0x18) stays guest.
    pub struct VidEngine: 0x1c {
        0x00 =>
            /// `mpPlayer` (`cMoviePlayer*`).
            pub player: u32,
        0x04 =>
            /// `mIsPlaying`.
            pub is_playing: i32,
        0x08 =>
            /// `mFrameUpdated`.
            pub frame_updated: i32,
        0x0c =>
            /// `mNumPause`.
            pub num_pause: i32,
        0x10 =>
            /// `mSavedDisplayFormat`.
            pub saved_display_format: i32,
        0x14 =>
            /// `mRestoreCutSceneMode`.
            pub restore_cut_scene_mode: i32,
    }
    skip [(0x18, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cDataManager` (engine + 0x51c). The vptr (+0xc) stays guest.
    pub struct DataManager: 0x10 {
        0x0 =>
            /// `mMaxDataInstances`.
            pub max_data_instances: i32,
        0x4 =>
            /// `mpDataInstanceHeap` (`tDataInstanceInfo*`, 0x18 each).
            pub data_instance_heap: u32,
        0x8 =>
            /// `mpEmptyDataInstanceList`.
            pub empty_data_instance_list: u32,
    }
    skip [(0xc, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptObjCameraManager` (engine + 0x6d0, + 0x7f0): its own fields. The cScriptObject
    /// header, the cScriptEntity part, the entity cameras and `mFocusBox` stay guest.
    pub struct ScriptObjCamMgr: 0x120 {
        0xd0 =>
            /// `mpCameraObjects` (`cScriptObjCamera*`).
            pub camera_objects: [u32; 2],
        0xd8 =>
            /// `mpTransitionObject` (`cScriptObjTransition*`).
            pub transition_object: u32,
        0xdc =>
            /// `mAttachedCameraObject`.
            pub attached_camera_object: [i32; 2],
        0xe4 =>
            /// `mMainCameraIndex`.
            pub main_camera_index: i32,
        0xe8 =>
            /// `mInTransition`.
            pub in_transition: i32,
        0xec =>
            /// `mCutOnBeat`.
            pub cut_on_beat: i32,
        0xf0 =>
            /// `mBeatOccurred`.
            pub beat_occurred: i32,
        0xf4 =>
            /// `mLastBeatTimeLeft`.
            pub last_beat_time_left: f32,
        0xf8 =>
            /// `mViewIndex`.
            pub view_index: i32,
        0x110 =>
            /// `mUseFocusBox`.
            pub use_focus_box: i32,
    }
    partial: true
}

impl ScriptObjCamMgr {
    /// `mEntityCameras[0]` (raw, generic entity code).
    pub const ENTITY_CAMERAS: u32 = 0x1c;
    /// The size of one `cScriptEntityCamera`.
    pub const ENTITY_CAMERA_SIZE: u32 = 0x14;
    /// `mFocusBox` (raw: FocusMan keeps its address).
    pub const FOCUS_BOX: u32 = 0x100;
}

ssx3_ee_rt::guest_record! {
    /// `tScriptObjEventWSAbort`: a world-script function to run when the script ends.
    pub struct ObjEventAbort: 0x8 {
        0x0 =>
            /// `hashID`.
            pub hash_id: u32,
        0x4 =>
            /// `worldSectionID`.
            pub world_section_id: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tScriptObjEventSound`: one script sound slot.
    pub struct ObjEventSound: 0xc {
        0x0 =>
            /// `soundHandle`, -1 for none.
            pub sound_handle: i32,
        0x4 =>
            /// `endSound`.
            pub end_sound: i32,
        0x8 =>
            /// `soundID`, -1 for none.
            pub sound_id: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptObjEvent` (engine + 0x92c): its own fields. The cScriptEntity part (0x0-0xb) and
    /// the cScriptObject part (0xc-0x1b) stay guest.
    pub struct ScriptObjEvent: 0xfc {
        0x1c =>
            /// `mAbortWorldScripts`.
            pub abort_world_scripts: [ObjEventAbort; 20],
        0xbc =>
            /// `mSounds`.
            pub sounds: [ObjEventSound; 4],
        0xec =>
            /// `mNumAbortWorldScripts`.
            pub num_abort_world_scripts: i32,
        0xf0 =>
            /// `mHasTriggeredSpeechEvents`.
            pub has_triggered_speech_events: i32,
        0xf4 =>
            /// `mCheckForStopOnSpeechEnd`.
            pub check_for_stop_on_speech_end: i32,
        0xf8 =>
            /// `mpSoundBankInfo` (`tScriptSoundBankInfo*`).
            pub sound_bank_info: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptAnimBankManager` (engine + 0xa28) and `cScriptSoundBankManager` (engine + 0xa38):
    /// the same three words. The vptr (+0xc) stays guest.
    pub struct BankManager: 0x10 {
        0x0 =>
            /// `mMemFlags`.
            pub mem_flags: i32,
        0x4 =>
            /// `mMaxBanks`.
            pub max_banks: i32,
        0x8 =>
            /// `mpBankInfo`: 0x14-byte anim or 0xc-byte sound records.
            pub bank_info: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptObjCamera` (tag "ScriptObjCam"): its own fields. The cScriptObject header
    /// (0x0-0xf) and the padding stay guest.
    pub struct ScriptObjCamera: 0x80 {
        0x10 =>
            /// `mpCameraManager` (`cScriptObjCameraManager*`).
            pub camera_manager: u32,
        0x14 =>
            /// `mpCameraEntity` (`cScriptEntityCamera*`).
            pub camera_entity: u32,
        0x18 =>
            /// `mWeight`.
            pub weight: f32,
        0x1c =>
            /// `mpCameraAlgorithm` (`cScriptAlgorithm*`).
            pub algorithm: u32,
        0x20 =>
            /// `mPlayerID`.
            pub player_id: i32,
        0x30 =>
            /// `mBaseTransform`, by rows.
            pub base_transform: [[f32; 4]; 4],
        0x70 =>
            /// `mBaseRotX`.
            pub base_rot_x: f32,
        0x74 =>
            /// `mBaseRotY`.
            pub base_rot_y: f32,
        0x78 =>
            /// `mBaseRotZ`.
            pub base_rot_z: f32,
        0x7c =>
            /// `mViewIndex`.
            pub view_index: i32,
    }
    partial: true
}

/// The engine's address: the word at `gp-0x84c` (0 before the app made it).
pub fn script_engine(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_sub(GP_SCRIPT_ENGINE);
    c.lw(at) as u32
}

/// The address of request `i` of the engine at `engine` (`engine + 0x2c0 + 0x24 i`).
pub fn request_at(engine: u32, i: u32) -> u32 {
    engine
        .wrapping_add(ScriptEngine::REQUESTS)
        .wrapping_add(ScriptRequest::SIZE.wrapping_mul(i))
}

/// The address of bank slot `i` of the engine at `engine` (`engine + 0x628 + 0x10 i`).
pub fn bank_slot_at(engine: u32, i: u32) -> u32 {
    engine
        .wrapping_add(ScriptEngine::BANK_SLOTS)
        .wrapping_add(ScriptBankInfo::SIZE.wrapping_mul(i))
}

/// Adopt the engine's 16 requests and 10 bank slots (`ScriptEngine_ctor`, after the engine).
pub fn adopt_slots(c: &mut Cpu, engine: u32) {
    for i in 0..REQUEST_COUNT {
        c.object::<ScriptRequest>(request_at(engine, i));
    }
    for i in 0..BANK_SLOT_COUNT {
        c.object::<ScriptBankInfo>(bank_slot_at(engine, i));
    }
}

/// `adopt_*`, `read_*` and `with_*` of one type.
macro_rules! access {
    ($ty:ident, $adopt:ident, $read:ident, $with:ident, $what:literal, $when:literal) => {
        #[doc = concat!("Adopt the ", $what, " at `at`, ", $when, ".")]
        pub fn $adopt(c: &mut Cpu, at: u32) -> &mut $ty {
            c.object::<$ty>(at)
        }

        #[doc = concat!("Read the ", $what, " at `at` (typed when live, else the guest words).")]
        pub fn $read<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&$ty) -> R) -> R {
            c.read_object(at, f)
        }

        #[doc = concat!("Change the ", $what, " at `at` (typed when live, else the guest words).")]
        pub fn $with<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut $ty) -> R) -> R {
            c.with_view(at, f)
        }
    };
}

access!(
    ScriptEngine,
    adopt_script_engine,
    read_script_engine,
    with_script_engine,
    "script engine",
    "at the first statement of `ScriptEngine_ctor`"
);
access!(
    ScriptRequest,
    adopt_request,
    read_request,
    with_request,
    "play request",
    "in `ScriptEngine_ctor` ([`adopt_slots`])"
);
access!(
    ScriptBankInfo,
    adopt_bank_slot,
    read_bank_slot,
    with_bank_slot,
    "script data bank slot",
    "in `ScriptEngine_ctor` ([`adopt_slots`])"
);
access!(
    VidEngine,
    adopt_vid_engine,
    read_vid_engine,
    with_vid_engine,
    "video engine",
    "in its constructor (engine + 0x500)"
);
access!(
    DataManager,
    adopt_data_manager,
    read_data_manager,
    with_data_manager,
    "data manager",
    "in its constructor (engine + 0x51c)"
);
access!(
    ScriptObjCamMgr,
    adopt_cam_mgr,
    read_cam_mgr,
    with_cam_mgr,
    "camera manager",
    "in its constructor (engine + 0x6d0, + 0x7f0)"
);
access!(
    ScriptObjEvent,
    adopt_obj_event,
    read_obj_event,
    with_obj_event,
    "event object",
    "in its constructor (engine + 0x92c)"
);
access!(
    BankManager,
    adopt_bank_manager,
    read_bank_manager,
    with_bank_manager,
    "anim or sound bank manager",
    "in its constructor (engine + 0xa28, + 0xa38)"
);
access!(
    ScriptObjCamera,
    adopt_script_obj_camera,
    read_script_obj_camera,
    with_script_obj_camera,
    "script camera",
    "in `ScriptObjCam_ctor`"
);

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::GuestObject;

    const ENGINE: u32 = 0x0010_0000;
    const CAMERA: u32 = 0x0010_2000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    fn word(c: &mut Cpu, at: u32) -> u32 {
        c.bus.read32(at)
    }

    /// Load `T` from a patterned block, put the inverted bytes under it and store it: the
    /// named fields come back (a whole struct: every byte but its skip ranges), the rest keeps
    /// the inverted bytes.
    fn round_trip<T: GuestObject>(
        at: u32,
        size: u32,
        fields: &[(&str, usize, usize)],
        skip: &[(usize, usize)],
        partial: bool,
    ) {
        let mut c = Cpu::detached();
        let bytes = pattern(size);
        c.bus.write_bytes(at, &bytes);
        let v = T::load(&mut c.bus, at);
        let inverted: Vec<u8> = bytes.iter().map(|b| !b).collect();
        c.bus.write_bytes(at, &inverted);
        v.store(&mut c.bus, at);
        let mut expect = inverted.clone();
        if partial {
            for &(_, off, n) in fields {
                expect[off..off + n].copy_from_slice(&bytes[off..off + n]);
            }
        } else {
            expect.copy_from_slice(&bytes);
            for &(off, n) in skip {
                expect[off..off + n].copy_from_slice(&inverted[off..off + n]);
            }
        }
        assert_eq!(c.bus.read_bytes(at, size as usize), expect);
    }

    macro_rules! round_trip {
        ($ty:ty, $at:expr) => {
            round_trip::<$ty>($at, <$ty>::SIZE, <$ty>::FIELDS, <$ty>::SKIP, <$ty>::PARTIAL)
        };
    }

    /// Every named range of the engine family, as offsets in the engine block.
    fn engine_spans() -> Vec<(usize, usize, &'static str)> {
        let mut spans = Vec::new();
        let mut add = |base: u32, fields: &[(&'static str, usize, usize)]| {
            for &(n, o, s) in fields {
                let o = base as usize + o;
                spans.push((o, o + s, n));
            }
        };
        add(0, ScriptEngine::FIELDS);
        for i in 0..REQUEST_COUNT {
            add(request_at(0, i), ScriptRequest::FIELDS);
        }
        for i in 0..BANK_SLOT_COUNT {
            add(bank_slot_at(0, i), ScriptBankInfo::FIELDS);
        }
        add(ScriptEngine::VID_ENGINE, VidEngine::FIELDS);
        add(ScriptEngine::DATA_MANAGER, DataManager::FIELDS);
        for m in ScriptEngine::CAM_MGR {
            add(m, ScriptObjCamMgr::FIELDS);
        }
        add(ScriptEngine::OBJ_EVENT, ScriptObjEvent::FIELDS);
        add(ScriptEngine::ANIM_BANKS, BankManager::FIELDS);
        add(ScriptEngine::SOUND_BANKS, BankManager::FIELDS);
        spans.sort_unstable();
        spans
    }

    #[test]
    fn layout() {
        ScriptEngine::check_layout();
        ScriptRequest::check_layout();
        ScriptBankInfo::check_layout();
        VidEngine::check_layout();
        DataManager::check_layout();
        ScriptObjCamMgr::check_layout();
        ScriptObjEvent::check_layout();
        BankManager::check_layout();
        ScriptObjCamera::check_layout();
        assert_eq!(ScriptEngine::SIZE, 0xa50);
        assert_eq!(ScriptRequest::SIZE, 0x24);
        assert_eq!(ScriptBankInfo::SIZE, 0x10);
        assert_eq!(VidEngine::SIZE, 0x1c);
        assert_eq!(DataManager::SIZE, 0x10);
        assert_eq!(ScriptObjCamMgr::SIZE, 0x120);
        assert_eq!(ScriptObjEvent::SIZE, 0xfc);
        assert_eq!(BankManager::SIZE, 0x10);
        assert_eq!(ScriptObjCamera::SIZE, 0x80);
        // The arrays end where the next member starts.
        assert_eq!(0x50 + 0x14 * 30, 0x2a8);
        assert_eq!(0x558 + 4 * 50, 0x620);
        assert_eq!(request_at(0, REQUEST_COUNT), ScriptEngine::VID_ENGINE);
        assert_eq!(bank_slot_at(0, BANK_SLOT_COUNT), 0x6c8);
        assert_eq!(0x1c + 8 * 20, 0xbc);
        assert_eq!(0xbc + 0xc * 4, 0xec);
        assert_eq!(
            ScriptObjCamMgr::ENTITY_CAMERAS + 9 * ScriptObjCamMgr::ENTITY_CAMERA_SIZE,
            0xd0
        );
        assert_eq!(ScriptEngine::CAM_MGR[1], ScriptEngine::CAM_MGR[0] + 0x120);
        assert_eq!(ScriptEngine::OBJ_GS, ScriptEngine::CAM_MGR[1] + 0x120);
        assert_eq!(ScriptEngine::OBJ_EVENT, ScriptEngine::OBJ_GS + 0x1c);
        assert_eq!(ScriptEngine::ANIM_BANKS, ScriptEngine::OBJ_EVENT + 0xfc);
    }

    /// No two objects of the engine family name the same byte, and the raw parts stay unnamed.
    #[test]
    fn the_engine_family_owns_disjoint_bytes() {
        let spans = engine_spans();
        for w in spans.windows(2) {
            assert!(w[0].1 <= w[1].0, "{:?} overlaps {:?}", w[0], w[1]);
        }
        assert!(spans.last().expect("fields").1 <= 0xa50);
        let mut raw: Vec<(usize, usize)> = vec![
            (0x2a8, 8),    // the cScriptDatabaseObject and cInSeqComm vptrs
            (0x518, 4),    // cVidEngine's vptr
            (0x528, 4),    // cDataManager's vptr
            (0x6c8, 8),    // padding
            (0x910, 0x1c), // cScriptObjGS
            (0x92c, 0x1c), // the event's cScriptEntity and cScriptObject parts
            (0xa34, 4),    // the anim bank manager's vptr
            (0xa44, 4),    // the sound bank manager's vptr
            (0xa4c, 4),    // padding
        ];
        for m in ScriptEngine::CAM_MGR {
            let m = m as usize;
            raw.push((m, 0xd0)); // header, entity part, entity cameras
            raw.push((m + 0xfc, 0x14)); // padding and mFocusBox
            raw.push((m + 0x114, 0xc)); // padding
        }
        for (o, n) in raw {
            for s in &spans {
                assert!(s.1 <= o || o + n <= s.0, "{s:?} names raw bytes at {o:#x}");
            }
        }
    }

    #[test]
    fn the_gp_word_holds_the_engine() {
        let mut c = Cpu::detached();
        c.g[GP][0] = 0x0050_0000;
        assert_eq!(script_engine(&mut c), 0);
        c.bus.write32(0x0050_0000 - 0x84c, ENGINE);
        assert_eq!(script_engine(&mut c), ENGINE);
    }

    #[test]
    fn slots_sit_where_the_engine_keeps_them() {
        assert_eq!(request_at(ENGINE, 0), ENGINE + 0x2c0);
        assert_eq!(request_at(ENGINE, 15), ENGINE + 0x4dc);
        assert_eq!(bank_slot_at(ENGINE, 0), ENGINE + 0x628);
        assert_eq!(bank_slot_at(ENGINE, 9), ENGINE + 0x6b8);
    }

    #[test]
    fn the_engine_view_round_trips_only_its_fields() {
        round_trip!(ScriptEngine, ENGINE);
        let mut c = Cpu::detached();
        c.bus.write_bytes(ENGINE, &pattern(0xa50));
        let w = [0x4c, 0x2a4, 0x2bc, 0x550, 0x61c, 0x624, 0xa48].map(|o| word(&mut c, ENGINE + o));
        read_script_engine(&mut c, ENGINE, |e| {
            assert_eq!(e.object_database[19], w[0]);
            assert_eq!(e.entity_database[29].reserved_player_id as u32, w[1]);
            assert_eq!(e.in_seq_heap, w[2]);
            assert_eq!(e.playing_nis_list as u32, w[3]);
            assert_eq!(e.anchor_table_db[49], w[4]);
            assert_eq!(e.idle_lists, w[5]);
            assert_eq!(e.curr_attaching_bank_num as u32, w[6]);
        });
        // A live engine keeps raw code's writes to the bytes it does not name.
        c.note_block(ENGINE, 0xa50);
        let mut expect = c.bus.read_bytes(ENGINE, 0xa50);
        adopt_script_engine(&mut c, ENGINE).playing_nis_list = 2;
        with_script_engine(&mut c, ENGINE, |e| e.entity_database[3].relation = 1);
        c.bus.write32(ENGINE + 0x2a8, 0x0048_1234);
        c.bus.write32(ENGINE + 0x7d0, 0x3f80_0000);
        expect[0x550..0x554].copy_from_slice(&2i32.to_le_bytes());
        expect[0x50 + 3 * 0x14 + 0xc..][..4].copy_from_slice(&1i32.to_le_bytes());
        expect[0x2a8..0x2ac].copy_from_slice(&0x0048_1234u32.to_le_bytes());
        expect[0x7d0..0x7d4].copy_from_slice(&0x3f80_0000u32.to_le_bytes());
        c.free_block(ENGINE);
        assert_eq!(c.bus.read_bytes(ENGINE, 0xa50), expect);
    }

    #[test]
    fn a_request_view_round_trips() {
        let at = request_at(ENGINE, 5);
        round_trip!(ScriptRequest, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x24));
        let (w0, w18, w20) = (
            word(&mut c, at),
            word(&mut c, at + 0x18),
            word(&mut c, at + 0x20),
        );
        let (h10, h12) = (c.bus.read16(at + 0x10), c.bus.read16(at + 0x12));
        read_request(&mut c, at, |r| {
            assert_eq!(r.player, w0);
            assert_eq!(r.purge_after_play as u16, h10);
            assert_eq!(r.load_pending as u16, h12);
            assert_eq!(r.play_speed_request.to_bits(), w18);
            assert_eq!(r.request_type as u32, w20);
        });
        with_request(&mut c, at, |r| {
            r.state = 4;
            r.load_pending = -1;
            r.play_speed_request = 0.5;
        });
        assert_eq!(word(&mut c, at + 4), 4);
        assert_eq!(c.bus.read16(at + 0x12), 0xffff);
        assert_eq!(c.bus.read16(at + 0x10), h10);
        assert_eq!(word(&mut c, at + 0x18), 0.5f32.to_bits());
    }

    #[test]
    fn a_bank_slot_view_round_trips() {
        let at = bank_slot_at(ENGINE, 3);
        round_trip!(ScriptBankInfo, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x10));
        let w = [0, 4, 8, 0xc].map(|o| word(&mut c, at + o));
        read_bank_slot(&mut c, at, |b| {
            assert_eq!(
                [
                    b.attach_handle,
                    b.data_identifier as u32,
                    b.async_handle,
                    b.dynamic_mem as u32
                ],
                w
            );
        });
        with_bank_slot(&mut c, at, |b| b.data_identifier = -1);
        assert_eq!(word(&mut c, at + 4), u32::MAX);
        assert_eq!(word(&mut c, at + 8), w[2]);
    }

    #[test]
    fn the_video_engine_view_leaves_its_vptr_alone() {
        let at = ENGINE + ScriptEngine::VID_ENGINE;
        round_trip!(VidEngine, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x1c));
        let (w4, w14, vptr) = (
            word(&mut c, at + 4),
            word(&mut c, at + 0x14),
            word(&mut c, at + 0x18),
        );
        assert_eq!(
            read_vid_engine(&mut c, at, |v| (
                v.is_playing as u32,
                v.restore_cut_scene_mode as u32
            )),
            (w4, w14)
        );
        with_vid_engine(&mut c, at, |v| v.num_pause = 1);
        assert_eq!(word(&mut c, at + 0xc), 1);
        assert_eq!(word(&mut c, at + 0x18), vptr);
    }

    #[test]
    fn the_data_manager_view_leaves_its_vptr_alone() {
        let at = ENGINE + ScriptEngine::DATA_MANAGER;
        round_trip!(DataManager, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x10));
        let (w0, w8, vptr) = (
            word(&mut c, at),
            word(&mut c, at + 8),
            word(&mut c, at + 0xc),
        );
        assert_eq!(
            read_data_manager(&mut c, at, |d| (
                d.max_data_instances as u32,
                d.empty_data_instance_list
            )),
            (w0, w8)
        );
        with_data_manager(&mut c, at, |d| d.data_instance_heap = 0x0020_0000);
        assert_eq!(word(&mut c, at + 4), 0x0020_0000);
        assert_eq!(word(&mut c, at + 0xc), vptr);
    }

    #[test]
    fn a_camera_manager_view_round_trips_only_its_fields() {
        let at = ENGINE + ScriptEngine::CAM_MGR[1];
        round_trip!(ScriptObjCamMgr, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x120));
        let w = [0xd4, 0xe0, 0xf4, 0xf8, 0x110].map(|o| word(&mut c, at + o));
        read_cam_mgr(&mut c, at, |m| {
            assert_eq!(m.camera_objects[1], w[0]);
            assert_eq!(m.attached_camera_object[1] as u32, w[1]);
            assert_eq!(m.last_beat_time_left.to_bits(), w[2]);
            assert_eq!(m.view_index as u32, w[3]);
            assert_eq!(m.use_focus_box as u32, w[4]);
        });
        // Live: FocusMan's focus box and the header stay raw.
        c.note_block(at, 0x120);
        let mut expect = c.bus.read_bytes(at, 0x120);
        adopt_cam_mgr(&mut c, at).view_index = -1;
        with_cam_mgr(&mut c, at, |m| m.beat_occurred = 1);
        c.bus.write32(at + 0x100, 0x3f80_0000);
        c.bus.write32(at + 0x8, 1);
        expect[0xf8..0xfc].copy_from_slice(&(-1i32).to_le_bytes());
        expect[0xf0..0xf4].copy_from_slice(&1i32.to_le_bytes());
        expect[0x100..0x104].copy_from_slice(&0x3f80_0000u32.to_le_bytes());
        expect[0x8..0xc].copy_from_slice(&1u32.to_le_bytes());
        c.free_block(at);
        assert_eq!(c.bus.read_bytes(at, 0x120), expect);
    }

    #[test]
    fn the_event_view_round_trips_only_its_fields() {
        let at = ENGINE + ScriptEngine::OBJ_EVENT;
        round_trip!(ScriptObjEvent, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0xfc));
        let w = [0x1c, 0xb8, 0xe8, 0xec, 0xf8].map(|o| word(&mut c, at + o));
        read_obj_event(&mut c, at, |e| {
            assert_eq!(e.abort_world_scripts[0].hash_id, w[0]);
            assert_eq!(e.abort_world_scripts[19].world_section_id as u32, w[1]);
            assert_eq!(e.sounds[3].sound_id as u32, w[2]);
            assert_eq!(e.num_abort_world_scripts as u32, w[3]);
            assert_eq!(e.sound_bank_info, w[4]);
        });
        let header = c.bus.read_bytes(at, 0x1c);
        with_obj_event(&mut c, at, |e| {
            e.sounds[1].sound_handle = -1;
            e.check_for_stop_on_speech_end = 0;
        });
        assert_eq!(word(&mut c, at + 0xbc + 0xc), u32::MAX);
        assert_eq!(word(&mut c, at + 0xf4), 0);
        assert_eq!(c.bus.read_bytes(at, 0x1c), header);
    }

    #[test]
    fn a_bank_manager_view_leaves_its_vptr_alone() {
        let at = ENGINE + ScriptEngine::SOUND_BANKS;
        round_trip!(BankManager, at);
        let mut c = Cpu::detached();
        c.bus.write_bytes(at, &pattern(0x10));
        let (w4, w8, vptr) = (
            word(&mut c, at + 4),
            word(&mut c, at + 8),
            word(&mut c, at + 0xc),
        );
        assert_eq!(
            read_bank_manager(&mut c, at, |b| (b.max_banks as u32, b.bank_info)),
            (w4, w8)
        );
        with_bank_manager(&mut c, at, |b| b.mem_flags = 0x11);
        assert_eq!(word(&mut c, at), 0x11);
        assert_eq!(word(&mut c, at + 0xc), vptr);
    }

    #[test]
    fn a_script_camera_view_round_trips_only_its_fields() {
        round_trip!(ScriptObjCamera, CAMERA);
        let mut c = Cpu::detached();
        c.bus.write_bytes(CAMERA, &pattern(0x80));
        let w = [0x14, 0x18, 0x30, 0x6c, 0x78, 0x7c].map(|o| word(&mut c, CAMERA + o));
        read_script_obj_camera(&mut c, CAMERA, |s| {
            assert_eq!(s.camera_entity, w[0]);
            assert_eq!(s.weight.to_bits(), w[1]);
            assert_eq!(s.base_transform[0][0].to_bits(), w[2]);
            assert_eq!(s.base_transform[3][3].to_bits(), w[3]);
            assert_eq!(s.base_rot_z.to_bits(), w[4]);
            assert_eq!(s.view_index as u32, w[5]);
        });
        let (header, pad) = (
            c.bus.read_bytes(CAMERA, 0x10),
            c.bus.read_bytes(CAMERA + 0x24, 0xc),
        );
        with_script_obj_camera(&mut c, CAMERA, |s| {
            s.weight = 1.0;
            s.base_transform[1][2] = -2.0;
        });
        assert_eq!(word(&mut c, CAMERA + 0x18), 1.0f32.to_bits());
        assert_eq!(word(&mut c, CAMERA + 0x30 + 0x18), (-2.0f32).to_bits());
        assert_eq!(c.bus.read_bytes(CAMERA, 0x10), header);
        assert_eq!(c.bus.read_bytes(CAMERA + 0x24, 0xc), pad);
    }

    /// The whole family live in one block: each object writes back only its own bytes, so the
    /// free gives the block with every change and nothing else.
    #[test]
    fn the_live_engine_family_writes_back_each_change_once() {
        let mut c = Cpu::detached();
        let bytes = pattern(0xa50);
        c.note_block(ENGINE, 0xa50);
        c.bus.write_bytes(ENGINE, &bytes);
        adopt_script_engine(&mut c, ENGINE);
        adopt_slots(&mut c, ENGINE);
        adopt_vid_engine(&mut c, ENGINE + ScriptEngine::VID_ENGINE);
        adopt_data_manager(&mut c, ENGINE + ScriptEngine::DATA_MANAGER);
        for m in ScriptEngine::CAM_MGR {
            adopt_cam_mgr(&mut c, ENGINE + m);
        }
        adopt_obj_event(&mut c, ENGINE + ScriptEngine::OBJ_EVENT);
        adopt_bank_manager(&mut c, ENGINE + ScriptEngine::ANIM_BANKS);
        adopt_bank_manager(&mut c, ENGINE + ScriptEngine::SOUND_BANKS);

        let mut expect = bytes;
        let mut put = |off: u32, v: u32| {
            expect[off as usize..][..4].copy_from_slice(&v.to_le_bytes());
        };
        with_script_engine(&mut c, ENGINE, |e| e.num_asyncs = 7);
        put(0x620, 7);
        with_request(&mut c, request_at(ENGINE, 15), |r| r.request_type = 1);
        put(0x2c0 + 15 * 0x24 + 0x20, 1);
        with_bank_slot(&mut c, bank_slot_at(ENGINE, 9), |b| b.dynamic_mem = 1);
        put(0x628 + 9 * 0x10 + 0xc, 1);
        with_vid_engine(&mut c, ENGINE + 0x500, |v| v.is_playing = 1);
        put(0x504, 1);
        with_data_manager(&mut c, ENGINE + 0x51c, |d| d.max_data_instances = 0x100);
        put(0x51c, 0x100);
        with_cam_mgr(&mut c, ENGINE + 0x7f0, |m| m.main_camera_index = 1);
        put(0x7f0 + 0xe4, 1);
        with_obj_event(&mut c, ENGINE + 0x92c, |e| e.sound_bank_info = 0);
        put(0x92c + 0xf8, 0);
        with_bank_manager(&mut c, ENGINE + 0xa38, |b| b.max_banks = 10);
        put(0xa38 + 4, 10);
        c.free_block(ENGINE);
        assert_eq!(c.bus.read_bytes(ENGINE, 0xa50), expect);
    }
}

//! `cSSXAudio` (0x7780, tag "SSXAudioSystem", `docs/plans/typed-state.md`): the game's audio
//! system, one allocation holding every sound system the game has, and `cPS2SoundManager`
//! (0x320, tag "PS2SoundManager"), the sound back end its `cSoundSys` owns.
//!
//! `SSXAUDIO_Init` allocates the one `cSSXAudio` (`gSSXAudio`, the word at `gp + 0x410`). Its
//! bases sit in the allocation as g++ 2.95 laid them out:
//!
//! - `cController` (0x0..0x5728): `cCrowdSys` with `cMidiSys` and `cBankSys` at [`CROWD_SYS`],
//!   `cMusicSys` at [`MUSIC_SYS`], `cSpeechSys` at [`SPEECH_SYS`], then `execFlag`;
//! - `cSSXAudio`'s own members (0x5728..0x6c90);
//! - the shared virtual bases: `cSoundSys` at [`SOUND_SYS`], `cBankManager` at [`BANK_MANAGER`]
//!   (`cAsyncSys` at its start, `cBankMonitor` at [`BANK_MONITOR`]: `cSndPlayOpts`, `cMonitor`,
//!   its own members), `cStreamSys` at [`STREAM_SYS`].
//!
//! Each base class exists once in the game, inside this allocation. [`SsxAudio`] names every data
//! member of every base and of `cSSXAudio` at its offset in the allocation; a base's members carry
//! the base's prefix (`music_`, `speech_`, `crowd_`, `async_`, `opts_`, `monitor_`,
//! `bank_monitor_`, `bank_manager_`, `stream_`, `sound_sys_`, `bank_sys_`, `midi_`), `cSSXAudio`'s
//! own have none. The struct is `partial`: it owns only its named fields. What stays guest bytes:
//!
//! - the vptrs and the g++ virtual-base pointers (virtual calls and base methods read them);
//! - the text buffers (song names, titles, artists and albums, the speech `.big` names, the swap
//!   bank's name and paths, the playlist names, the async loader's file names): string code fills
//!   and reads them by pointer; their offsets are the constants below;
//! - the stream loudness bytes (`mRMSData`), the async loader's `mHandle` (the SND library writes
//!   it through `SNDbankadd(&mHandle, ...)`) and the play options' `mDefault` (a `SNDPLAYOPTS`);
//! - padding.
//!
//! The heap blocks the bases point to (the bank instances, the bank-monitor instances, the crowd
//! instances, the stream and speech instances, the play-option level arrays) are their own
//! allocations.
//!
//! [`read_audio`] and [`with_audio`] take the allocation's address; [`read_audio_base`] and
//! [`with_audio_base`] take a base's `this` and the base's offset, for the base methods. All use
//! the guest bytes when no typed audio system lives at the address (a fixture's). None adopts.

use ssx3_ee_rt::Cpu;

/// The allocation tag of `cSSXAudio`.
pub const TAG: &str = "SSXAudioSystem";
/// `gSSXAudio`: the word at `gp + 0x410` holds the allocation's address.
pub const GP_SSX_AUDIO: i32 = 0x410;

/// The audio system while its constructors run: the creator adopts it at its allocation and
/// sets `gSSXAudio` only after them, so code that finds the audio system through `gSSXAudio`
/// (the monitor timers' constructor) asks for this instead. 0 when none is being built.
#[derive(Default)]
pub struct Building(pub u32);

/// `cController`: the allocation's start.
pub const CONTROLLER: u32 = 0x0;
/// `cCrowdSys` (with `cMidiSys` and `cBankSys`, all at 0).
pub const CROWD_SYS: u32 = 0x0;
/// `cMidiSys`.
pub const MIDI_SYS: u32 = 0x0;
/// `cBankSys`.
pub const BANK_SYS: u32 = 0x0;
/// `cMusicSys`.
pub const MUSIC_SYS: u32 = 0x118;
/// `cSpeechSys`.
pub const SPEECH_SYS: u32 = 0x5560;
/// `cSoundSys`, the shared virtual base.
pub const SOUND_SYS: u32 = 0x6c90;
/// `cBankManager`, the shared virtual base.
pub const BANK_MANAGER: u32 = 0x6c98;
/// `cAsyncSys`, `cBankManager`'s first base.
pub const ASYNC_SYS: u32 = BANK_MANAGER;
/// `cBankMonitor` (and its `cMonitor` and `cSndPlayOpts`), `cBankManager`'s second base.
pub const BANK_MONITOR: u32 = BANK_MANAGER + 0x1d8;
/// `cMonitor`.
pub const MONITOR: u32 = BANK_MONITOR;
/// `cSndPlayOpts`.
pub const SND_PLAY_OPTS: u32 = BANK_MONITOR;
/// `cStreamSys`, the shared virtual base.
pub const STREAM_SYS: u32 = 0x7768;

ssx3_ee_rt::guest_record! {
    /// A g++ 2.95 pointer to a `cController` member function (`tSndCallback`,
    /// `tMonitorCallback`): the `this` adjustment, the virtual slot and the function.
    pub struct MemberFn: 0x8 {
        0x00 =>
            /// `__delta`: added to `this` before the call.
            pub delta: i16,
        0x02 =>
            /// `__index`: the vtable slot of a virtual function, -1 for a non-virtual one.
            pub index: i16,
        0x04 =>
            /// `__pfn`: the function (a virtual one's `__delta2` instead).
            pub pfn: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tCrowdEventData` (0x18): one cheer category's sample variations.
    pub struct CrowdEventData: 0x18 {
        0x00 =>
            /// `mNumEventData`: samples loaded (at most 5).
            pub num_event_data: i32,
        0x04 =>
            /// `mpData`: the loaded samples, 0 for none.
            pub data: [u32; 5],
    }
}

ssx3_ee_rt::guest_record! {
    /// `tCrowdData` (0x54): one crowd intensity's cheers (`crowd.inf`).
    pub struct CrowdData: 0x54 {
        0x00 =>
            /// `mTrick`: the TRICK%d samples.
            pub trick: CrowdEventData,
        0x18 =>
            /// `mFall`: the FALL%d samples.
            pub fall: CrowdEventData,
        0x30 =>
            /// `mAnticipate`: the ANTICIPATE%d samples.
            pub anticipate: CrowdEventData,
        0x48 =>
            /// `mAttack`: the cheer's volume ramp time (ATTACK%d).
            pub attack: f32,
        0x4c =>
            /// `mDecay`: its decay time (DECAY%d).
            pub decay: f32,
        0x50 =>
            /// `mMaxBend`: the cheer's bend scale (MAXBEND%d).
            pub max_bend: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `cCircBuffer` (0x10): a FIFO of ints in a heap array ("CircFIFOBuff").
    pub struct CircBuffer: 0x10 {
        0x00 =>
            /// `ArraySize`: entries of `array`.
            pub array_size: i32,
        0x04 =>
            /// `Array`: the entries.
            pub array: u32,
        0x08 =>
            /// `Head`: the push index.
            pub head: i32,
        0x0c =>
            /// `Tail`: the pop and peek index.
            pub tail: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `cMonitorInstance` (0x2c): one of the monitor's 48 timed callbacks.
    pub struct MonitorInstance: 0x2c {
        0x00 =>
            /// `mEnabled`: 1 while it counts.
            pub enabled: i32,
        0x04 =>
            /// `mCountReset`: the period in ticks, -1 for a free instance.
            pub count_reset: i32,
        0x08 =>
            /// `mCountdown`: ticks to the next call.
            pub countdown: i32,
        0x0c =>
            /// `mCallback`: the `tMonitorCallback` called each period.
            pub callback: MemberFn,
        0x14 =>
            /// `mCounter`.
            pub counter: i32,
        0x18 =>
            /// `mPtr`: `Create`'s pointer argument.
            pub ptr: u32,
        0x1c =>
            /// `mData1`: `Create`'s first data word.
            pub data1: i32,
        0x20 =>
            /// `mData2`.
            pub data2: i32,
        0x24 =>
            /// `mData3`.
            pub data3: i32,
        0x28 =>
            /// `mData4`.
            pub data4: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tSpeechRequest` (0x20): one pending speech request.
    pub struct SpeechRequest: 0x20 {
        0x00 =>
            /// `used`: 1 while the slot holds a request.
            pub used: i32,
        0x04 =>
            /// `timer`: frames left (180 when added).
            pub timer: i32,
        0x08 =>
            /// `instance`: the speech instance it is for (0 or 1).
            pub instance: i32,
        0x0c =>
            /// `id`: the request key.
            pub id: i32,
        0x10 =>
            /// `object`: the `cRider` it is about.
            pub object: u32,
        0x14 =>
            /// `userInfo`: the speaker's identity.
            pub user_info: i32,
        0x18 =>
            /// `radius`: the speech's radius.
            pub radius: f32,
        0x1c =>
            /// `callback`: a `void (*)(int)` for the started speech, 0 for none.
            pub callback: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tAttachSoundStruct` (0x30): a sound attached to an object of the world.
    pub struct AttachSound: 0x30 {
        0x00 =>
            /// `used`: 1 while the slot is taken.
            pub used: i32,
        0x04 =>
            /// `inst`: the object's `tInstanceRecord`.
            pub inst: u32,
        0x08 =>
            /// `mesh`: the part that moves the sound, -1 for the whole object.
            pub mesh: i32,
        0x10 =>
            /// `pos`: where the sound is (a `t4Vector`; the bank monitor keeps its address).
            pub pos: [f32; 4],
        0x20 =>
            /// `patch`: the sound's patch.
            pub patch: i32,
        0x24 =>
            /// `handle`: the bank-monitor handle it plays on.
            pub handle: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tSoundVolume` (0x10): one volume control.
    pub struct SoundVolume: 0x10 {
        0x00 =>
            /// `setVolume`: what it is set to.
            pub set_volume: f32,
        0x04 =>
            /// `curVolume`: that times its scale.
            pub cur_volume: f32,
        0x08 =>
            /// `duckedVolume`: times its duck level.
            pub ducked_volume: f32,
        0x0c =>
            /// `appliedVolume`: times its mix level (sounds read it through a pointer).
            pub applied_volume: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tAudioMix` (0x28): a mix: the controls' levels in percent (-1 keeps one) and its fade time.
    pub struct AudioMix: 0x28 {
        0x00 =>
            /// `musicLevel`.
            pub music_level: i32,
        0x04 =>
            /// `djLevel`.
            pub dj_level: i32,
        0x08 =>
            /// `paLevel`.
            pub pa_level: i32,
        0x0c =>
            /// `characterLevel`.
            pub character_level: i32,
        0x10 =>
            /// `boardLevel`.
            pub board_level: i32,
        0x14 =>
            /// `collisionLevel`.
            pub collision_level: i32,
        0x18 =>
            /// `ambientLevel`.
            pub ambient_level: i32,
        0x1c =>
            /// `arcadeSFXLevel`.
            pub arcade_sfx_level: i32,
        0x20 =>
            /// `arcadeSpeechLevel`.
            pub arcade_speech_level: i32,
        0x24 =>
            /// `time`: seconds to get there.
            pub time: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tAvalanchePositionalData` (0x20, `visualfx/avalanche.h`): where an avalanche sounds.
    pub struct AvalanchePositionalData: 0x20 {
        0x00 =>
            /// `m_averagePosition`: a `t4Vector` (the bank monitor keeps its address).
            pub average_position: [f32; 4],
        0x10 =>
            /// `m_averageScale`.
            pub average_scale: f32,
        0x14 =>
            /// `m_distance`: the nearest object's.
            pub distance: f32,
        0x18 =>
            /// `m_numNodes`.
            pub num_nodes: i32,
        0x1c =>
            /// `m_isRockAvalanche`: a `bool32`.
            pub is_rock_avalanche: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cSSXAudio`, the whole allocation (every base's members at their allocation offsets).
    pub struct SsxAudio: 0x7780 {
        0x0004 =>
            /// `mBank`: the bank of each play-option level (`int[4]`, "mBank").
            pub bank_sys_bank: u32,
        0x0008 =>
            /// `mPatch`: the patch of each level (`int[4]`, "mPath").
            pub bank_sys_patch: u32,
        0x0010 =>
            /// `mMidiBanks`: the `tMidiBank` (bank, data) of each level ("MIDIBANKS").
            pub midi_banks: u32,
        0x0014 =>
            /// `mNumInstances`: the crowd instances, one per viewport.
            pub crowd_num_instances: i32,
        0x0018 =>
            /// `mpCrowdInstances`: the `cCrowdInstance` array ("CrowdInstances").
            pub crowd_instances: u32,
        0x001c =>
            /// `mCrowdData`: each intensity's cheers (`CROWD_GetData` hands out their addresses).
            pub crowd_data: [CrowdData; 3],
        0x011c =>
            /// `mSongConfig`: each song's `cSongConfiguration`.
            pub music_song_config: [u32; 64],
        0x04fc =>
            /// `mNumSongs`: songs in `music.inf`.
            pub music_num_songs: i32,
        0x0500 =>
            /// `mNumActiveSongs`: songs in the active list (at most 64).
            pub music_num_active_songs: i32,
        0x0504 =>
            /// `mNumFESongs`: songs with ADDTOFE.
            pub music_num_fe_songs: i32,
        0x0508 =>
            /// `mCurrentSongNum`: the current song.
            pub music_current_song_num: i32,
        0x0510 =>
            /// `mActiveMap`: a bit for each active song (`tSongMask`).
            pub music_active_map: u64,
        0x0518 =>
            /// `mDefaultActiveMap`: the stored active map.
            pub music_default_active_map: u64,
        0x0520 =>
            /// `mSongInstance`: the playing `cSongInstance`, 0 for none.
            pub music_song_instance: u32,
        0x0524 =>
            /// `mFadeStep`: the base-volume fade's step per tick.
            pub music_fade_step: f32,
        0x0528 =>
            /// `mFadeVolume`: the faded volume.
            pub music_fade_volume: f32,
        0x052c =>
            /// `mFadeTarget`: the fade's target volume.
            pub music_fade_target: i32,
        0x0530 =>
            /// `mSongPlaying`: a song is playing.
            pub music_song_playing: i32,
        0x0534 =>
            /// `mMusicState`: the current music state, -1 at a song's start.
            pub music_state: i32,
        0x0538 =>
            /// `mCategory`: 1 for each CATEGORY of each song.
            pub music_category: [[i32; 5]; 64],
        0x0a38 =>
            /// `mCategoryCount`: active songs per category.
            pub music_category_count: [i32; 5],
        0x554c =>
            /// `mMPFFile`: the MPF data buffer (0x6400, "MPF data file").
            pub music_mpf_file: u32,
        0x5550 =>
            /// `mpMpfFile`: the async file handle of the MPF load.
            pub music_mpf_file_handle: u32,
        0x5554 =>
            /// `mShortcut`.
            pub music_shortcut: i32,
        0x5564 =>
            /// `mSpeechInstance`: the two `cSpeechInstance` pointers ("mSpeechInstance").
            pub speech_instance: u32,
        0x5568 =>
            /// `mpBankMem`: the speech bank buffer ("bank mem").
            pub speech_bank_mem: u32,
        0x556c =>
            /// `mCallback`: a `void (*)(int)` for the started speech, 0 for none.
            pub speech_callback: u32,
        0x5570 =>
            /// `mCallbackInstance`: the instance `speech_callback` is armed for, -1 for none.
            pub speech_callback_instance: i32,
        0x5578 =>
            /// `mRequest`: the pending speech requests.
            pub speech_request: [SpeechRequest; 10],
        0x5720 =>
            /// `execFlag`: 0 from the constructor.
            pub exec_flag: i32,
        0x5728 =>
            /// `mLanguageBigFile`: the open speech `.big` of the chosen language, 0 for none.
            pub language_big_file: i32,
        0x572c =>
            /// `mSpeechLanguage`: the language it is for.
            pub speech_language: i32,
        0x5730 =>
            /// `mFrontEndDJVolume`: always 1: the menus' DJ volume (handed out by address).
            pub front_end_dj_volume: f32,
        0x5734 =>
            /// `mGruntPatchCycle`: the next patch of a cycling grunt.
            pub grunt_patch_cycle: i32,
        0x5738 =>
            /// `mSpeechVolumeID`: the control the last line plays at (`eVolumeControl`, or 11).
            pub speech_volume_id: i32,
        0x573c =>
            /// `mUsedBetweenEventsPicks`: a bit for each line between events already used.
            pub used_between_events_picks: i32,
        0x5740 =>
            /// `mPendingLine8422`: the DJ has line 8422 to say.
            pub pending_line_8422: i32,
        0x5744 =>
            /// `mPendingPlaceLine`: the DJ has the place line to say.
            pub pending_place_line: i32,
        0x5748 =>
            /// `mPlaceLineRider`: the rider the place line is about.
            pub place_line_rider: i32,
        0x574c =>
            /// `mPendingBetweenEventsLine`: a line between events is due.
            pub pending_between_events_line: i32,
        0x5750 =>
            /// `mPendingBetweenEventsLine2`: the same line; nothing sets it.
            pub pending_between_events_line2: i32,
        0x5754 =>
            /// `mPendingBonusBetweenEventsLine`: the bonus line between events is due.
            pub pending_bonus_between_events_line: i32,
        0x5758 =>
            /// `mPendingLocationPartLine`: the line about a part of a location is due.
            pub pending_location_part_line: i32,
        0x575c =>
            /// `mPendingLocationPart`: the part it is about, -1 for all of it.
            pub pending_location_part: i32,
        0x5760 =>
            /// `mPendingOtherLine`: only cleared.
            pub pending_other_line: i32,
        0x5764 =>
            /// `unk_5764`: unnamed in the reference.
            pub unk_5764: i32,
        0x5768 =>
            /// `mPendingChoiceLine`: the choice line is due.
            pub pending_choice_line: i32,
        0x576c =>
            /// `mPendingPeakLine8378`: line 8378 is due.
            pub pending_peak_line_8378: i32,
        0x5770 =>
            /// `mPendingLocationLine`: the location line is due.
            pub pending_location_line: i32,
        0x5774 =>
            /// `mSongAnnouncePending`: a song announcement is due.
            pub song_announce_pending: i32,
        0x5778 =>
            /// `mSongAnnounceNum`: the song's number in the speech bank.
            pub song_announce_num: i32,
        0x577c =>
            /// `mPendingLine8492`: line 8492 is due.
            pub pending_line_8492: i32,
        0x5780 =>
            /// `mLine8492Played`: line 8492 was said.
            pub line_8492_played: i32,
        0x5784 =>
            /// `mPendingPeakLine8491`: line 8491 is due.
            pub pending_peak_line_8491: i32,
        0x5788 =>
            /// `mRiderRemarkPending`: a rider's remark on a rival is due.
            pub rider_remark_pending: i32,
        0x578c =>
            /// `mFirstTimeOnPeak`: the first visit of the peak.
            pub first_time_on_peak: i32,
        0x5790 =>
            /// `mPeakIntroDone`: 0: the DJ opens with the introduction.
            pub peak_intro_done: i32,
        0x5794 =>
            /// `mChoiceLineFirstTime`: the choice line is said for the first time.
            pub choice_line_first_time: i32,
        0x5798 =>
            /// `mQueuedBetweenEventsPick`: the line between events to say next, -1 for any.
            pub queued_between_events_pick: i32,
        0x579c =>
            /// `mFirstTimeOnTrack`: the first visit of each track.
            pub first_time_on_track: [i32; 23],
        0x57f8 =>
            /// `mEventResultPending`: the DJ has the last event to comment on.
            pub event_result_pending: i32,
        0x57fc =>
            /// `mEventFinished`: the last event was finished.
            pub event_finished: i32,
        0x5800 =>
            /// `mEventResultPlace`: its place in the last heat, -1 for none.
            pub event_result_place: i32,
        0x5804 =>
            /// `mEventResultFrags`: riders knocked down in all heats.
            pub event_result_frags: i32,
        0x5808 =>
            /// `mEventResultUberTricks`: uber tricks in all heats.
            pub event_result_uber_tricks: i32,
        0x580c =>
            /// `mLastEventResultLine`: the subject of the last comment, -1 for none.
            pub last_event_result_line: i32,
        0x5810 =>
            /// `mEventResultLocation`: where the last event was.
            pub event_result_location: i32,
        0x5814 =>
            /// `mLastTransportTrack`: where the last transport left, `kMAX_LOCATIONS` for none.
            pub last_transport_track: i32,
        0x5818 =>
            /// `mScriptedDJLine`: a script has the DJ.
            pub scripted_dj_line: i32,
        0x581c =>
            /// `mLastUberLevel`: the focus rider's uber level a frame ago.
            pub last_uber_level: i32,
        0x5820 =>
            /// `mUberViewIndex`: ... and its view.
            pub uber_view_index: i32,
        0x5824 =>
            /// `mGateDropHeat`: the heat the gate dropped for.
            pub gate_drop_heat: i32,
        0x5828 =>
            /// `mStopSpeechOnResume`: the map screen ended the waiting lines.
            pub stop_speech_on_resume: i32,
        0x582c =>
            /// `mGruntCycle`: the tick of the event's start.
            pub grunt_cycle: i32,
        0x5830 =>
            /// `mWindVolume`: the wind's volume (handed out by address).
            pub wind_volume: f32,
        0x5834 =>
            /// `mWindPlaying`: the wind plays.
            pub wind_playing: i32,
        0x5878 =>
            /// `mNextUsedBank`: the swap bank to load next.
            pub next_used_bank: i32,
        0x597c =>
            /// `mPlayHistory`: what was said or played lately, 5 words an entry (200).
            pub play_history: CircBuffer,
        0x598c =>
            /// `mRailType`: the rail's surface.
            pub rail_type: i32,
        0x5990 =>
            /// `mLastCarveEdging`: by rider, a frame ago.
            pub last_carve_edging: [f32; 10],
        0x59b8 =>
            /// `mLastGlide`: by rider, a frame ago.
            pub last_glide: [f32; 10],
        0x59e0 =>
            /// `mTurboHandle`: the boost loop's handle.
            pub turbo_handle: i32,
        0x59e4 =>
            /// `mTurboRef`: the riders who boost.
            pub turbo_ref: i32,
        0x59e8 =>
            /// `mNeedLift`: by rider: a sound for leaving the ground is due.
            pub need_lift: [i32; 6],
        0x5a00 =>
            /// `AttachedSounds`: the sounds attached to objects of the world.
            pub attached_sounds: [AttachSound; 30],
        0x5fa0 =>
            /// `mpAmbienceQuery`: the ambience `tWorldPainterQuery` of each view.
            pub ambience_query: [u32; 2],
        0x5fa8 =>
            /// `mPointsLastValue`: the points a frame ago.
            pub points_last_value: i32,
        0x5fac =>
            /// `mPointsEventHandle`: the points sound's handle.
            pub points_event_handle: i32,
        0x5fb0 =>
            /// `mSFXPaused`: the effects are paused.
            pub sfx_paused: i32,
        0x5fb4 =>
            /// `mAudioPaused`: all sound is paused.
            pub audio_paused: i32,
        0x5fb8 =>
            /// `mCharLandHandle`: the landing grunt's handle.
            pub char_land_handle: i32,
        0x5fbc =>
            /// `mCharLiftHandle`: the take-off grunt's handle.
            pub char_lift_handle: i32,
        0x5fc0 =>
            /// `mLastPatchRID`: the mountain part whose banks are in (an init sets its low byte).
            pub last_patch_rid: u32,
        0x5fc4 =>
            /// `mPlayingTone`: the big challenge's tone plays.
            pub playing_tone: i32,
        0x5fc8 =>
            /// `mToneHandle`: its handle.
            pub tone_handle: i32,
        0x5fcc =>
            /// `mThunderHandle`: the thunder's handle.
            pub thunder_handle: i32,
        0x5fd0 =>
            /// `mCurBigChallengeType`: the big challenge's kind.
            pub cur_big_challenge_type: i32,
        0x5fd4 =>
            /// `mInBigChallenge`: a big challenge runs.
            pub in_big_challenge: i32,
        0x5fd8 =>
            /// `mBigChallengeStarting`: a big challenge starts.
            pub big_challenge_starting: i32,
        0x5fdc =>
            /// `mUberSpinHandle`: the uber spin's handle, -1 for none.
            pub uber_spin_handle: i32,
        0x5fe0 =>
            /// `mBoostBarPreviousValue`: by view.
            pub boost_bar_previous_value: [i32; 2],
        0x5fe8 =>
            /// `mBoostBarPitchMult`: by view (4.12 fixed point).
            pub boost_bar_pitch_mult: [u16; 2],
        0x5fec =>
            /// `mUberSecPreviousValue`: by view.
            pub uber_sec_previous_value: [i32; 2],
        0x5ff4 =>
            /// `mAvalancheLoopHandle`: the avalanche loop's handle.
            pub avalanche_loop_handle: i32,
        0x6000 =>
            /// `mAvalancheHitPositions`: the last blocks to land (`t4Vector`s).
            pub avalanche_hit_positions: [[f32; 4]; 3],
        0x6030 =>
            /// `mAvalancheHitHandles`: their sounds' handles.
            pub avalanche_hit_handles: [i32; 3],
        0x603c =>
            /// `mAvalancheHitIndex`: the next of them.
            pub avalanche_hit_index: i32,
        0x6040 =>
            /// `mAvalancheInstanceCount`: the avalanche loop's users.
            pub avalanche_instance_count: i32,
        0x6050 =>
            /// `mAvalancheData`: where the avalanche is heard from.
            pub avalanche_data: AvalanchePositionalData,
        0x6070 =>
            /// `mpAvalancheRiderIndex`: the rider it is heard by (an index, despite the name).
            pub avalanche_rider_index: i32,
        0x6074 =>
            /// `mCurTrickPower`: by view, 0 to 1.
            pub cur_trick_power: [f32; 2],
        0x607c =>
            /// `mLastTime`: the last update's time.
            pub last_time: i32,
        0x6080 =>
            /// `mLastWipeoutRecoverPercent`: by view.
            pub last_wipeout_recover_percent: [f32; 2],
        0x6088 =>
            /// `mPausedSFXForMapScreen`: the map screen paused the effects.
            pub paused_sfx_for_map_screen: i32,
        0x608c =>
            /// `mRadioModeID`: what plays on the mountain (`eRadioModeID`).
            pub radio_mode_id: i32,
        0x6090 =>
            /// `mFrontEndRadioModeID`: ... when the menus started.
            pub front_end_radio_mode_id: i32,
        0x6098 =>
            /// `mRadioPlayList`: a bit for each song of the player's own list (`tSongMask`).
            pub radio_play_list: u64,
        0x60a0 =>
            /// `mOverlayLevel`: the loops' volume over a song (handed out by address).
            pub overlay_level: f32,
        0x6234 =>
            /// `mNumPlayLists`: the playlists read.
            pub num_play_lists: i32,
        0x6238 =>
            /// `mPlayListIndex`: the selected playlist.
            pub play_list_index: i32,
        0x623c =>
            /// `mRiderMusicEvent`: the song's part for what the rider does.
            pub rider_music_event: i32,
        0x6240 =>
            /// `mNextRiderMusicEvent`: ... and the one to follow.
            pub next_rider_music_event: i32,
        0x6244 =>
            /// `mJumpAirTime`: the jump the music is turned down for.
            pub jump_air_time: f32,
        0x6248 =>
            /// `mJumpMaxAirTime`: its longest air time.
            pub jump_max_air_time: f32,
        0x624c =>
            /// `mJumpVolumeAirTime`: its volume's air time.
            pub jump_volume_air_time: f32,
        0x6250 =>
            /// `mJumpCountdown`: frames to the jump.
            pub jump_countdown: i32,
        0x6254 =>
            /// `mInTransport`: a transport runs.
            pub in_transport: i32,
        0x6258 =>
            /// `mBonusLineQueued`: the bonus line is queued.
            pub bonus_line_queued: i32,
        0x625c =>
            /// `mpMusicTriggerQuery`: the music-trigger `tWorldPainterQuery` of each view.
            pub music_trigger_query: [u32; 2],
        0x6264 =>
            /// `mLastMusicTriggerType`: the painted trigger the rider is in, -1 for none.
            pub last_music_trigger_type: i32,
        0x6268 =>
            /// `mLastMusicTriggerValue`: its value.
            pub last_music_trigger_value: i32,
        0x626c =>
            /// `unk_626C`: unnamed in the reference.
            pub unk_626c: i32,
        0x6270 =>
            /// `mMusicTriggerReady`: a music trigger may fire.
            pub music_trigger_ready: i32,
        0x6274 =>
            /// `mMusicRequestPending`: a music request is due.
            pub music_request_pending: i32,
        0x6278 =>
            /// `mMusicRequest`: the request (`eMusicRequest`).
            pub music_request: i32,
        0x627c =>
            /// `mRaceMusicOn`: the race's music plays.
            pub race_music_on: i32,
        0x6280 =>
            /// `mPathfinderCanChangeVolume`: the music may set its own volume.
            pub pathfinder_can_change_volume: i32,
        0x6284 =>
            /// `mTransportTrack`: where the transport goes, `kMAX_LOCATIONS` for none.
            pub transport_track: i32,
        0x6288 =>
            /// `mMusicRampState`: an `eMusicRampState`.
            pub music_ramp_state: i32,
        0x628c =>
            /// `mMusicRampCounter`: frames into the ramp.
            pub music_ramp_counter: i32,
        0x6290 =>
            /// `mFrontEndMusicMode`: the menu's music, 10 for none.
            pub front_end_music_mode: i32,
        0x6294 =>
            /// `mReplayMusicStarted`: the replay started its song.
            pub replay_music_started: i32,
        0x6298 =>
            /// `mReplaySongPlaying`: ... or kept the race's.
            pub replay_song_playing: i32,
        0x629c =>
            /// `mLastMusicState`: the last music state.
            pub last_music_state: i32,
        0x62a0 =>
            /// `mMusicEventOwner`: the rider `rider_music_event` is for, -1 for none.
            pub music_event_owner: i32,
        0x62a4 =>
            /// `mLastPlaylistSong`: the playlist's last song.
            pub last_playlist_song: i32,
        0x62a8 =>
            /// `mLoadingLoopHandle`: the loading screen loop's handle.
            pub loading_loop_handle: i32,
        0x62ac =>
            /// `mSavedSongNum`: the song before the podium's.
            pub saved_song_num: i32,
        0x62b0 =>
            /// `mAudioMode`: an `eSOUNDDEF_MODE` (3: four channels).
            pub audio_mode: i32,
        0x62b4 =>
            /// `mArcadeSFX`: the arcade effects are on.
            pub arcade_sfx: i32,
        0x62b8 =>
            /// `mDJSpeech`: the DJ speaks.
            pub dj_speech: i32,
        0x62bc =>
            /// `mSoundVolume`: the controls by `eVolumeControl` (handed out by address).
            pub sound_volume: [SoundVolume; 11],
        0x636c =>
            /// `mCharacterVolume`: each character's voice (handed out by address).
            pub character_volume: [f32; 10],
        0x6394 =>
            /// `mDuckLevel`: each control's duck level.
            pub duck_level: [f32; 11],
        0x63c0 =>
            /// `mDucking`: a fade to `duck_final_value` is on.
            pub ducking: i32,
        0x63c4 =>
            /// `mCurDuck`: ... of these controls (`eDuckControls`).
            pub cur_duck: u32,
        0x63c8 =>
            /// `mDuckStep`: the duck fade's step.
            pub duck_step: f32,
        0x63cc =>
            /// `mDuckFinalValue`: its target.
            pub duck_final_value: f32,
        0x63d0 =>
            /// `mDuckCurValue`: its level.
            pub duck_cur_value: f32,
        0x63d4 =>
            /// `mDuckStream`: the stream the others are turned down for, 3 for none.
            pub duck_stream: i32,
        0x63d8 =>
            /// `mDuckScale`: the stream duck's level.
            pub duck_scale: f32,
        0x63dc =>
            /// `mStreamIsDucked`: the stream duck is on.
            pub stream_is_ducked: i32,
        0x63e0 =>
            /// `mDuckedStreamHasStarted`: ... and its stream started.
            pub ducked_stream_has_started: i32,
        0x63e4 =>
            /// `mMixLevel`: each control's mix level.
            pub mix_level: [f32; 11],
        0x6410 =>
            /// `mMixing`: a fade to `mix_final_value` is on.
            pub mixing: i32,
        0x6414 =>
            /// `mMixStep`: each control's mix step.
            pub mix_step: [f32; 11],
        0x6440 =>
            /// `mMixFinalValue`: each control's mix target.
            pub mix_final_value: [f32; 11],
        0x646c =>
            /// `mLastMix`: the last mix applied.
            pub last_mix: i32,
        0x6470 =>
            /// `mPreset`: an `eSoundPreset`.
            pub preset: i32,
        0x6474 =>
            /// `mAudioUpdateState`: an `eUpdateState`.
            pub audio_update_state: i32,
        0x6478 =>
            /// `mNumAudioMixes`: the mixes read.
            pub num_audio_mixes: i32,
        0x647c =>
            /// `mAudioMixes`: the mixes of `audiomix.inf`.
            pub audio_mixes: [AudioMix; 25],
        0x6864 =>
            /// `mRMSFrameTick`: frames into the stream's loudness data.
            pub rms_frame_tick: i32,
        0x6c50 =>
            /// `mRMSSize`: bytes of loudness data.
            pub rms_size: i32,
        0x6c54 =>
            /// `mRMSDataFrameRate`: their rate (60).
            pub rms_data_frame_rate: i32,
        0x6c58 =>
            /// `mValidRMSData`: 0 always: nothing fills the data in retail.
            pub valid_rms_data: i32,
        0x6c5c =>
            /// `mLastRMSDuckLevel`: the last loudness duck.
            pub last_rms_duck_level: f32,
        0x6c60 =>
            /// `mRMSStepFrame`: the loudness fade's frame.
            pub rms_step_frame: i32,
        0x6c64 =>
            /// `mRMSStepValue`: its step.
            pub rms_step_value: f32,
        0x6c68 =>
            /// `mRMSCurValue`: its level.
            pub rms_cur_value: f32,
        0x6c6c =>
            /// `mRMSFinalValue`: its target.
            pub rms_final_value: f32,
        0x6c70 =>
            /// `mTrackBankLoaded`: banks 8 and 9 are loaded.
            pub track_bank_loaded: [i32; 2],
        0x6c78 =>
            /// `mTrackBankLoadedSection`: ... the track they are of.
            pub track_bank_loaded_section: [i32; 2],
        0x6c80 =>
            /// `mpMixQuery`: the mix `tWorldPainterQuery` of each view.
            pub mix_query: [u32; 2],
        0x6c88 =>
            /// `mPlayIntroMovieWithDJ`: the intro movie plays with the DJ.
            pub play_intro_movie_with_dj: i32,
        0x6c90 =>
            /// `pManager`: the `cPS2SoundManager`.
            pub sound_sys_manager: u32,
        0x6c9c =>
            /// `mBusy`: a load runs.
            pub async_busy: i32,
        0x6ca0 =>
            /// `mFileIndex`: the next file-name slot (mod 6).
            pub async_file_index: i32,
        0x6e24 =>
            /// `mUserHandle`: the queued loads' bank numbers.
            pub async_user_handle: CircBuffer,
        0x6e34 =>
            /// `mFilenameIndex`: their file-name slots.
            pub async_filename_index: CircBuffer,
        0x6e44 =>
            /// `mMemType`: their `eSoundMemLocation`s.
            pub async_mem_type: CircBuffer,
        0x6e54 =>
            /// `mMainMemFlags`: their main-memory flags.
            pub async_main_mem_flags: CircBuffer,
        0x6e64 =>
            /// `mpBuffer`: the shared load buffer ("AsyncSysBuffer").
            pub async_buffer: u32,
        0x6e68 =>
            /// `mBufferSize`: its size.
            pub async_buffer_size: i32,
        0x6e8c =>
            /// `mInst`: the open play-option level (volatile).
            pub opts_inst: i32,
        0x6e90 =>
            /// `mCurrent`: each level's `SNDPLAYOPTS` (4, "mCurrent").
            pub opts_current: u32,
        0x6e94 =>
            /// `mPosition`: each level's position (`const t4Vector*`).
            pub opts_position: [u32; 4],
        0x6ea4 =>
            /// `mPosStatic`: each level's static-position flag (`int[4]`).
            pub opts_pos_static: u32,
        0x6ea8 =>
            /// `mBaseVol`: each level's volume (`int[4]`).
            pub opts_base_vol: u32,
        0x6eac =>
            /// `mVolControl`: each level's volume pointer (`float*[4]`).
            pub opts_vol_control: u32,
        0x6eb0 =>
            /// `mCallback`: each level's `tSndCallback`.
            pub opts_callback: [MemberFn; 4],
        0x6ed0 =>
            /// `mPtr`: each level's user pointer (`void*[4]`).
            pub opts_ptr: u32,
        0x6ed4 =>
            /// `mViewport`: each level's viewport (`int[4]`).
            pub opts_viewport: u32,
        0x6ed8 =>
            /// `mVanish`: each level's vanish distance (`float[4]`).
            pub opts_vanish: u32,
        0x6edc =>
            /// `mRadius`: each level's radius (`float[4]`).
            pub opts_radius: u32,
        0x6ee0 =>
            /// `mDelay`: each level's `cDelayOpts` (4).
            pub opts_delay: u32,
        0x6ee4 =>
            /// `mExternalVol`: each level's flag (`int[4]`).
            pub opts_external_vol: u32,
        0x6ee8 =>
            /// `mMapToMaxVol`: each level's (`int[4]`).
            pub opts_map_to_max_vol: u32,
        0x6eec =>
            /// `mCloseOnEnd`: each level's flag (`int[4]`).
            pub opts_close_on_end: u32,
        0x6ef0 =>
            /// `mTwoPlayerPan`: each level's flag (`int[4]`).
            pub opts_two_player_pan: u32,
        0x6ef4 =>
            /// `mTwoPlayerSide`: each level's side (`int[4]`).
            pub opts_two_player_side: u32,
        0x6ef8 =>
            /// `mCounter`: 100 Hz ticks while not paused (volatile).
            pub monitor_counter: i32,
        0x6efc =>
            /// `mLastCounter`: the counter at the last `MONITOR_Delta`.
            pub monitor_last_counter: i32,
        0x6f00 =>
            /// `mReEntryCheck`: raised around `MONITOR_Create`'s search.
            pub monitor_re_entry_check: i32,
        0x6f04 =>
            /// `mPaused`: the counter stands.
            pub monitor_paused: i32,
        0x6f08 =>
            /// `mMonitorInstance`: the timed callbacks (callbacks get their addresses).
            pub monitor_instance: [MonitorInstance; 48],
        0x774c =>
            /// `mReEntry`: raised around `BANKMONITOR_Create`'s search (volatile).
            pub bank_monitor_re_entry: i32,
        0x7750 =>
            /// `mDopplerEnable`: 1 from the constructor.
            pub bank_monitor_doppler_enable: i32,
        0x7754 =>
            /// `mPositionalEnable`: 1 from the constructor.
            pub bank_monitor_positional_enable: i32,
        0x7758 =>
            /// `mBankMonitorPaused`: the monitored sounds are paused.
            pub bank_monitor_paused: i32,
        0x775c =>
            /// `mBankMonitorInstance`: the 64 `cBankMonitorInstance`s.
            pub bank_monitor_instance: u32,
        0x7760 =>
            /// `mMaxBanks`: bank slots (28).
            pub bank_manager_max_banks: i32,
        0x7764 =>
            /// `mBank`: the `cBankInstance` array ("BankInstances").
            pub bank_manager_bank: u32,
        0x776c =>
            /// `mNumStreams`: stream slots (3).
            pub stream_num_streams: i32,
        0x7770 =>
            /// `mStreamInstance`: the `cStreamInstance` pointers ("StreamArray").
            pub stream_instance: u32,
    }
    partial: true
}

impl SsxAudio {
    /// `cBankSys`'s pointer to the shared `cBankManager` (`this + 0x6c98`).
    pub const BANK_SYS_VBASE: u32 = 0x0;
    /// The primary vptr (`cSSXAudio_vtbl`).
    pub const VPTR: u32 = 0xc;
    /// `cMusicSys`'s pointer to the shared `cStreamSys`.
    pub const MUSIC_SYS_VBASE: u32 = MUSIC_SYS;
    /// `cMusicSys`'s vptr (`cSSXAudio_cMusicSys_vtbl`).
    pub const MUSIC_SYS_VPTR: u32 = MUSIC_SYS + 0x5440;
    /// `cSpeechSys`'s pointer to the shared `cStreamSys`.
    pub const SPEECH_SYS_VBASE: u32 = SPEECH_SYS;
    /// `cSpeechSys`'s vptr (`cSSXAudio_cSpeechSys_vtbl`).
    pub const SPEECH_SYS_VPTR: u32 = SPEECH_SYS + 0x1bc;
    /// `cSoundSys`'s vptr (`cSSXAudio_cSoundSys_vtbl`).
    pub const SOUND_SYS_VPTR: u32 = SOUND_SYS + 0x4;
    /// `cAsyncSys`'s vptr, `cBankManager`'s own (`cSSXAudio_cBankManager_vtbl`).
    pub const BANK_MANAGER_VPTR: u32 = BANK_MANAGER + 0x1d4;
    /// `cSndPlayOpts`'s pointer to the shared `cSoundSys`.
    pub const OPTS_VBASE: u32 = SND_PLAY_OPTS;
    /// `cMonitor`'s vptr in the bank monitor (`cSSXAudio_cBankMonitor_vtbl`).
    pub const BANK_MONITOR_VPTR: u32 = BANK_MONITOR + 0x8d8;
    /// `cStreamSys`'s pointer to the shared `cBankManager`.
    pub const STREAM_SYS_VBASE: u32 = STREAM_SYS;

    /// `mBasePath` (`cMusicSys`): 0x20 bytes, the music's base path (`music.inf` BASEPATH).
    pub const MUSIC_BASE_PATH: u32 = MUSIC_SYS + 0x104;
    pub const MUSIC_BASE_PATH_LEN: u32 = 0x20;
    /// `mSongName[64][11]` (`cMusicSys`): each song's section name.
    pub const MUSIC_SONG_NAME: u32 = MUSIC_SYS + 0x124;
    pub const MUSIC_SONG_NAME_STRIDE: u32 = 11;
    /// `mDisplaySongName[64][100]` (`cMusicSys`): each song's TITLE.
    pub const MUSIC_DISPLAY_SONG_NAME: u32 = MUSIC_SYS + 0x934;
    /// `mDisplaySongArtist[64][100]` (`cMusicSys`): each song's ARTIST.
    pub const MUSIC_DISPLAY_SONG_ARTIST: u32 = MUSIC_SYS + 0x2234;
    /// `mDisplaySongAlbum[64][100]` (`cMusicSys`): each song's ALBUM.
    pub const MUSIC_DISPLAY_SONG_ALBUM: u32 = MUSIC_SYS + 0x3b34;
    /// The stride of the three display arrays.
    pub const MUSIC_DISPLAY_STRIDE: u32 = 100;
    /// Songs in the song list (`kMaxSongs`).
    pub const MAX_SONGS: u32 = 64;
    /// `mBigFileName[5][0x14]` (`cSpeechSys`): "audio/speech.big", then a `.big` per language.
    pub const SPEECH_BIG_FILE_NAME: u32 = SPEECH_SYS + 0x158;
    pub const SPEECH_BIG_FILE_NAME_STRIDE: u32 = 0x14;
    /// `mUsedBank[64]`: the bank loaded in the swap slot.
    pub const USED_BANK: u32 = 0x5838;
    pub const USED_BANK_LEN: u32 = 0x40;
    /// `mSwapBasePath[128]`.
    pub const SWAP_BASE_PATH: u32 = 0x587c;
    pub const SWAP_BASE_PATH_LEN: u32 = 0x80;
    /// `mAemsSysName[128]`.
    pub const AEMS_SYS_NAME: u32 = 0x58fc;
    pub const AEMS_SYS_NAME_LEN: u32 = 0x80;
    /// `mPlayListName[20][20]`: `data/config`'s playlists.
    pub const PLAY_LIST_NAME: u32 = 0x60a4;
    pub const PLAY_LIST_NAME_STRIDE: u32 = 20;
    /// `mRMSData[1000]`: the stream's loudness bytes (signed).
    pub const RMS_DATA: u32 = 0x6868;
    pub const RMS_DATA_LEN: u32 = 1000;
    /// `mHandle` (`cAsyncSys`): the load's file handle; the SND library writes it by address.
    pub const ASYNC_HANDLE: u32 = ASYNC_SYS;
    /// `mFilename[6][64]` (`cAsyncSys`): the queued loads' file names.
    pub const ASYNC_FILENAME: u32 = ASYNC_SYS + 0xc;
    pub const ASYNC_FILENAME_STRIDE: u32 = 0x40;
    /// `mDefault` (`cSndPlayOpts`): the default `SNDPLAYOPTS` (0x18).
    pub const OPTS_DEFAULT: u32 = SND_PLAY_OPTS + 0x4;
    pub const SNDPLAYOPTS_SIZE: u32 = 0x18;
    /// The stride of `attached_sounds`, `sound_volume`, `audio_mixes`, `monitor_instance` and
    /// `speech_request`.
    pub const ATTACH_SOUND_SIZE: u32 = 0x30;
    pub const SOUND_VOLUME_SIZE: u32 = 0x10;
    pub const AUDIO_MIX_SIZE: u32 = 0x28;
    pub const MONITOR_INSTANCE_SIZE: u32 = 0x2c;
    pub const SPEECH_REQUEST_SIZE: u32 = 0x20;
}

/// The allocation that holds the base at `base_ptr`, a base at `base_offset` of it.
pub fn audio_of(base_ptr: u32, base_offset: u32) -> u32 {
    base_ptr.wrapping_sub(base_offset)
}

/// Read the audio system at `addr` (the typed one when it lives there, else the guest bytes).
pub fn read_audio<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the audio system at `addr` (the typed one when it lives there, else the guest bytes).
pub fn with_audio<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut SsxAudio) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the audio system around the base at `base_ptr` (`this` of a base method, the base at
/// `base_offset`, e.g. [`MUSIC_SYS`]).
pub fn read_audio_base<R>(
    c: &mut Cpu,
    base_ptr: u32,
    base_offset: u32,
    f: impl FnOnce(&SsxAudio) -> R,
) -> R {
    read_audio(c, audio_of(base_ptr, base_offset), f)
}

/// Change the audio system around the base at `base_ptr` (the base at `base_offset`).
pub fn with_audio_base<R>(
    c: &mut Cpu,
    base_ptr: u32,
    base_offset: u32,
    f: impl FnOnce(&mut SsxAudio) -> R,
) -> R {
    with_audio(c, audio_of(base_ptr, base_offset), f)
}

/// `audio + 0x62bc`: the first of `SsxAudio::sound_volume`'s 11 records.
const SOUND_VOLUME_AT: u32 = 0x62bc;

/// The vbase word of the audio system at `audio` at `offset` (one of [`SsxAudio`]'s five
/// `*_VBASE` constants): the typed word when adopted, else the guest word.
pub fn audio_vbase(c: &mut Cpu, audio: u32, offset: u32) -> u32 {
    crate::vbase::vbase(c, audio.wrapping_add(offset))
}

ssx3_ee_rt::guest_struct! {
    /// The four words of a `tSoundVolume` record read through a pointer that names no live
    /// `SsxAudio`'s record (a view of the guest bytes).
    struct VolumeBlock: 0x10 {
        0x00 => set_volume: f32,
        0x04 => cur_volume: f32,
        0x08 => ducked_volume: f32,
        0x0c => applied_volume: f32,
    }
}

/// The index of the live audio system's `sound_volume` record `ptr` names, with the system's
/// address (`gSSXAudio` live and `ptr` one of its 11 records), else `None`.
fn live_volume_slot(c: &mut Cpu, ptr: u32) -> Option<(u32, usize)> {
    let gp = c.g[ssx3_ee_rt::cpu::reg::GP][0] as u32;
    let audio = c.bus.read32(gp.wrapping_add(GP_SSX_AUDIO as u32));
    let rel = ptr.wrapping_sub(audio.wrapping_add(SOUND_VOLUME_AT));
    let size = SsxAudio::SOUND_VOLUME_SIZE;
    if audio == 0 || rel >= 11 * size || !rel.is_multiple_of(size) {
        return None;
    }
    c.live_object::<SsxAudio>(audio)?;
    Some((audio, (rel / size) as usize))
}

fn volume_from(b: &VolumeBlock) -> SoundVolume {
    let mut bytes = [0u8; 0x10];
    for (i, v) in [
        b.set_volume,
        b.cur_volume,
        b.ducked_volume,
        b.applied_volume,
    ]
    .into_iter()
    .enumerate()
    {
        bytes[4 * i..4 * i + 4].copy_from_slice(&v.to_bits().to_le_bytes());
    }
    <SoundVolume as ssx3_ee_rt::guest_struct::GuestField>::from_le(&bytes)
}

/// Read the `mSoundVolume` record a stored pointer names: the typed `sound_volume[i]` when
/// `gSSXAudio` is live and `ptr` is one of its 11 records, else a view of the guest bytes.
pub fn read_volume_at<R>(c: &mut Cpu, ptr: u32, f: impl FnOnce(&SoundVolume) -> R) -> R {
    if let Some((audio, i)) = live_volume_slot(c, ptr) {
        return read_audio(c, audio, |a| f(&a.sound_volume[i]));
    }
    c.read_object::<VolumeBlock, _>(ptr, |b| f(&volume_from(b)))
}

/// Change the `mSoundVolume` record a stored pointer names (the same resolution as
/// [`read_volume_at`]; a view is written straight back).
pub fn with_volume_at<R>(c: &mut Cpu, ptr: u32, f: impl FnOnce(&mut SoundVolume) -> R) -> R {
    if let Some((audio, i)) = live_volume_slot(c, ptr) {
        return with_audio(c, audio, |a| f(&mut a.sound_volume[i]));
    }
    c.with_view::<VolumeBlock, _>(ptr, |b| {
        let mut v = volume_from(b);
        let r = f(&mut v);
        b.set_volume = v.set_volume;
        b.cur_volume = v.cur_volume;
        b.ducked_volume = v.ducked_volume;
        b.applied_volume = v.applied_volume;
        r
    })
}

ssx3_ee_rt::guest_record! {
    /// `tPS2SoundMemNode` (0x18): one sound-RAM allocation node.
    pub struct Ps2SoundMemNode: 0x18 {
        0x00 =>
            /// `index`: the node's own index, the memory handle `AllocSoundMem` returns.
            pub index: i32,
        0x04 =>
            /// `lowAddr`: -1 while unused.
            pub low_addr: i32,
        0x08 =>
            /// `highAddr`: -1 while unused.
            pub high_addr: i32,
        0x0c =>
            /// `size`.
            pub size: i32,
        0x10 =>
            /// `state`: 0 unused, 1 free, 2 used.
            pub state: i32,
        0x14 =>
            /// `next`: the next node of its chain, -1 ends it.
            pub next: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cPS2SoundManager`: the vptr (+0) and the padding at +0x314 stay guest bytes.
    pub struct Ps2SoundManager: 0x320 {
        0x0004 =>
            /// `mSoundHeap`: the driver's heap (0x32000, "mSoundHeap").
            pub sound_heap: u32,
        0x0008 =>
            /// `mModeGroup`: the mode group `SetMode` applied (2 after mode 3, 1 after others).
            pub mode_group: i32,
        0x000c =>
            /// `mNodes`: the sound-RAM allocation nodes.
            pub nodes: [Ps2SoundMemNode; 32],
        0x030c =>
            /// `mMainMemHighAddr`: the top of the free sound RAM (allocations grow down).
            pub main_mem_high_addr: i32,
        0x0310 =>
            /// `mUnusedNodeHead`: the head of the unused-node chain.
            pub unused_node_head: i32,
        0x0318 =>
            /// `mFreeNodeHead`: the head of the free-block list, sorted by address.
            pub free_node_head: i32,
        0x031c =>
            /// `mMemLoadLimited`: `SetSoundMemLoadLimits` is on (allocations fail with -2).
            pub mem_load_limited: i32,
    }
    partial: true
}

/// The allocation tag of `cPS2SoundManager`.
pub const PS2_SOUND_MANAGER_TAG: &str = "PS2SoundManager";

impl Ps2SoundManager {
    /// The vptr (`cPS2SoundManager_vtbl`).
    pub const VPTR: u32 = 0x0;
    /// Sound-RAM allocation nodes (`kPS2SOUNDMANAGER_MAX_SOUNDMEM_ALLOCS`).
    pub const NODES: usize = 32;
}

/// Read the sound manager at `addr` (the typed one when it lives there, else the guest bytes).
pub fn read_ps2_sound_manager<R>(
    c: &mut Cpu,
    addr: u32,
    f: impl FnOnce(&Ps2SoundManager) -> R,
) -> R {
    c.read_object(addr, f)
}

/// Change the sound manager at `addr` (the typed one when it lives there, else the guest bytes).
pub fn with_ps2_sound_manager<R>(
    c: &mut Cpu,
    addr: u32,
    f: impl FnOnce(&mut Ps2SoundManager) -> R,
) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::GuestObject;
    use ssx3_ee_rt::guest_struct::GuestField;

    const AT: u32 = 0x0010_0000;

    fn at(name: &str) -> u32 {
        SsxAudio::FIELDS
            .iter()
            .find(|f| f.0 == name)
            .map(|f| f.1 as u32)
            .unwrap_or_else(|| panic!("no field {name}"))
    }

    /// A record loaded from a byte pattern, and the pattern.
    fn pattern<T: GuestField>() -> (T, Vec<u8>) {
        let b: Vec<u8> = (0..T::SIZE).map(|i| (i * 7 + 1) as u8).collect();
        (T::from_le(&b), b)
    }

    fn word(b: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }

    #[test]
    fn layout() {
        SsxAudio::check_layout();
        assert_eq!(SsxAudio::SIZE, 0x7780);
        Ps2SoundManager::check_layout();
        assert_eq!(Ps2SoundManager::SIZE, 0x320);
        assert_eq!(<MemberFn as GuestField>::SIZE, 0x8);
        assert_eq!(<CrowdEventData as GuestField>::SIZE, 0x18);
        assert_eq!(<CrowdData as GuestField>::SIZE, 0x54);
        assert_eq!(<CircBuffer as GuestField>::SIZE, 0x10);
        assert_eq!(<MonitorInstance as GuestField>::SIZE, 0x2c);
        assert_eq!(<SpeechRequest as GuestField>::SIZE, 0x20);
        assert_eq!(<AttachSound as GuestField>::SIZE, 0x30);
        assert_eq!(<SoundVolume as GuestField>::SIZE, 0x10);
        assert_eq!(<AudioMix as GuestField>::SIZE, 0x28);
        assert_eq!(<AvalanchePositionalData as GuestField>::SIZE, 0x20);
        assert_eq!(<Ps2SoundMemNode as GuestField>::SIZE, 0x18);
    }

    #[test]
    fn bases_sit_where_the_reference_puts_them() {
        assert_eq!((CONTROLLER, CROWD_SYS, MIDI_SYS, BANK_SYS), (0, 0, 0, 0));
        // cMusicSys's non-virtual part is 0x5448, cSpeechSys's 0x1c0 (then cController's data).
        assert_eq!(SPEECH_SYS, MUSIC_SYS + 0x5448);
        assert_eq!(at("exec_flag"), SPEECH_SYS + 0x1c0);
        // cBankManager: cAsyncSys (0x1d8), cBankMonitor (0x8f0), its two words; cStreamSys follows.
        assert_eq!(ASYNC_SYS, BANK_MANAGER);
        assert_eq!(BANK_MONITOR, 0x6e70);
        assert_eq!(STREAM_SYS, BANK_MANAGER + 0xad0);
        assert_eq!(SOUND_SYS + 0x8, BANK_MANAGER);
        assert_eq!(SsxAudio::MUSIC_SYS_VPTR, 0x5558);
        assert_eq!(SsxAudio::SPEECH_SYS_VPTR, 0x571c);
        assert_eq!(SsxAudio::BANK_MANAGER_VPTR, BANK_MANAGER + 0x1d4);
        assert_eq!(SsxAudio::BANK_MONITOR_VPTR, BANK_MANAGER + 0xab0);
        assert_eq!(
            SsxAudio::MUSIC_DISPLAY_SONG_ALBUM + 64 * SsxAudio::MUSIC_DISPLAY_STRIDE,
            at("music_mpf_file")
        );
        assert_eq!(
            SsxAudio::SPEECH_BIG_FILE_NAME + 5 * SsxAudio::SPEECH_BIG_FILE_NAME_STRIDE,
            SsxAudio::SPEECH_SYS_VPTR
        );
        assert_eq!(
            SsxAudio::PLAY_LIST_NAME + 20 * SsxAudio::PLAY_LIST_NAME_STRIDE,
            at("num_play_lists")
        );
        assert_eq!(SsxAudio::RMS_DATA + SsxAudio::RMS_DATA_LEN, at("rms_size"));
        assert_eq!(
            SsxAudio::ASYNC_FILENAME + 6 * SsxAudio::ASYNC_FILENAME_STRIDE,
            at("async_user_handle")
        );
        assert_eq!(
            SsxAudio::OPTS_DEFAULT + SsxAudio::SNDPLAYOPTS_SIZE,
            at("opts_inst")
        );
    }

    #[test]
    fn named_offsets_match_the_reference() {
        // (field, the base's offset + the reference's CHECK_OFFSET in the base)
        let table = [
            ("bank_sys_bank", 0x004),
            ("bank_sys_patch", 0x008),
            ("midi_banks", 0x010),
            ("crowd_num_instances", 0x014),
            ("crowd_instances", 0x018),
            ("crowd_data", 0x01c),
            ("music_song_config", MUSIC_SYS + 0x0004),
            ("music_num_songs", MUSIC_SYS + 0x03e4),
            ("music_current_song_num", MUSIC_SYS + 0x03f0),
            ("music_active_map", MUSIC_SYS + 0x03f8),
            ("music_song_instance", MUSIC_SYS + 0x0408),
            ("music_state", MUSIC_SYS + 0x041c),
            ("music_category", MUSIC_SYS + 0x0420),
            ("music_category_count", MUSIC_SYS + 0x0920),
            ("music_mpf_file", MUSIC_SYS + 0x5434),
            ("music_shortcut", MUSIC_SYS + 0x543c),
            ("speech_instance", SPEECH_SYS + 0x004),
            ("speech_callback_instance", SPEECH_SYS + 0x010),
            ("speech_request", SPEECH_SYS + 0x018),
            ("exec_flag", 0x5720),
            ("language_big_file", 0x5728),
            ("unk_5764", 0x5764),
            ("first_time_on_track", 0x579c),
            ("event_result_pending", 0x57f8),
            ("next_used_bank", 0x5878),
            ("play_history", 0x597c),
            ("attached_sounds", 0x5a00),
            ("ambience_query", 0x5fa0),
            ("boost_bar_pitch_mult", 0x5fe8),
            ("avalanche_hit_positions", 0x6000),
            ("avalanche_data", 0x6050),
            ("avalanche_rider_index", 0x6070),
            ("radio_play_list", 0x6098),
            ("num_play_lists", 0x6234),
            ("music_trigger_query", 0x625c),
            ("audio_mode", 0x62b0),
            ("sound_volume", 0x62bc),
            ("character_volume", 0x636c),
            ("mix_final_value", 0x6440),
            ("audio_mixes", 0x647c),
            ("rms_frame_tick", 0x6864),
            ("rms_size", 0x6c50),
            ("mix_query", 0x6c80),
            ("play_intro_movie_with_dj", 0x6c88),
            ("sound_sys_manager", SOUND_SYS),
            ("async_busy", ASYNC_SYS + 0x004),
            ("async_file_index", ASYNC_SYS + 0x008),
            ("async_user_handle", ASYNC_SYS + 0x18c),
            ("async_main_mem_flags", ASYNC_SYS + 0x1bc),
            ("async_buffer", ASYNC_SYS + 0x1cc),
            ("async_buffer_size", ASYNC_SYS + 0x1d0),
            ("opts_inst", SND_PLAY_OPTS + 0x01c),
            ("opts_current", SND_PLAY_OPTS + 0x020),
            ("opts_position", SND_PLAY_OPTS + 0x024),
            ("opts_callback", SND_PLAY_OPTS + 0x040),
            ("opts_two_player_side", SND_PLAY_OPTS + 0x084),
            ("monitor_counter", MONITOR + 0x088),
            ("monitor_paused", MONITOR + 0x094),
            ("monitor_instance", MONITOR + 0x098),
            ("bank_monitor_re_entry", BANK_MONITOR + 0x8dc),
            ("bank_monitor_paused", BANK_MONITOR + 0x8e8),
            ("bank_monitor_instance", BANK_MONITOR + 0x8ec),
            ("bank_manager_max_banks", BANK_MANAGER + 0xac8),
            ("bank_manager_bank", BANK_MANAGER + 0xacc),
            ("stream_num_streams", STREAM_SYS + 0x004),
            ("stream_instance", STREAM_SYS + 0x008),
        ];
        for (name, off) in table {
            assert_eq!(at(name), off, "{name}");
        }
        let ps2 = |name: &str| {
            Ps2SoundManager::FIELDS
                .iter()
                .find(|f| f.0 == name)
                .map(|f| f.1)
                .unwrap()
        };
        assert_eq!(ps2("sound_heap"), 0x004);
        assert_eq!(ps2("mode_group"), 0x008);
        assert_eq!(ps2("nodes"), 0x00c);
        assert_eq!(ps2("main_mem_high_addr"), 0x30c);
        assert_eq!(ps2("unused_node_head"), 0x310);
        assert_eq!(ps2("free_node_head"), 0x318);
        assert_eq!(ps2("mem_load_limited"), 0x31c);
    }

    #[test]
    fn record_members_sit_at_the_reference_offsets() {
        let (m, b) = pattern::<MonitorInstance>();
        assert_eq!(m.count_reset as u32, word(&b, 0x04));
        assert_eq!(m.callback.index, i16::from_le_bytes([b[0xe], b[0xf]]));
        assert_eq!(m.callback.pfn, word(&b, 0x10));
        assert_eq!(m.data4 as u32, word(&b, 0x28));
        let (a, b) = pattern::<AttachSound>();
        assert_eq!(a.pos[0].to_bits(), word(&b, 0x10));
        assert_eq!(a.patch as u32, word(&b, 0x20));
        assert_eq!(a.handle as u32, word(&b, 0x24));
        let (d, b) = pattern::<CrowdData>();
        assert_eq!(d.fall.data[4], word(&b, 0x18 + 0x14));
        assert_eq!(d.max_bend.to_bits(), word(&b, 0x50));
        let (r, b) = pattern::<SpeechRequest>();
        assert_eq!(r.object, word(&b, 0x10));
        assert_eq!(r.callback, word(&b, 0x1c));
        let (x, b) = pattern::<AudioMix>();
        assert_eq!(x.time.to_bits(), word(&b, 0x24));
        let (v, b) = pattern::<SoundVolume>();
        assert_eq!(v.applied_volume.to_bits(), word(&b, 0xc));
        let (q, b) = pattern::<CircBuffer>();
        assert_eq!(q.tail as u32, word(&b, 0xc));
        let (p, b) = pattern::<AvalanchePositionalData>();
        assert_eq!(p.is_rock_avalanche as u32, word(&b, 0x1c));
        let (n, b) = pattern::<Ps2SoundMemNode>();
        assert_eq!(n.next as u32, word(&b, 0x14));
    }

    #[test]
    fn a_base_pointer_reaches_its_allocation() {
        let mut c = Cpu::detached();
        c.bus.write32(AT + BANK_MANAGER + 0xac8, 28);
        let max = read_audio_base(&mut c, AT + BANK_MANAGER, BANK_MANAGER, |a| {
            a.bank_manager_max_banks
        });
        assert_eq!(max, 28);
        with_audio_base(&mut c, AT + STREAM_SYS, STREAM_SYS, |a| {
            a.stream_num_streams = 3
        });
        assert_eq!(c.bus.read32(AT + STREAM_SYS + 0x4), 3);
        assert!(
            c.live_object::<SsxAudio>(AT).is_none(),
            "a view does not adopt"
        );
        c.object::<SsxAudio>(AT).music_num_songs = 45;
        let n = read_audio_base(&mut c, AT + MUSIC_SYS, MUSIC_SYS, |a| a.music_num_songs);
        assert_eq!(n, 45, "the live object, not the stale bytes");
    }

    /// The three cases of `read_volume_at`/`with_volume_at`: a live system's record, a record
    /// of a system that is not live, and a pointer elsewhere.
    #[test]
    fn a_volume_pointer_resolves_three_ways() {
        use ssx3_ee_rt::cpu::reg::GP;
        let mut c = Cpu::detached();
        c.g[GP][0] = 0x0020_0000;
        let rec = |i: u32| AT + SOUND_VOLUME_AT + 0x10 * i;
        // Not live: a view of the bytes, written straight back.
        c.bus.write32(0x0020_0000 + GP_SSX_AUDIO as u32, AT);
        c.bus.write32(rec(2) + 0xc, 0.25f32.to_bits());
        assert_eq!(read_volume_at(&mut c, rec(2), |v| v.applied_volume), 0.25);
        with_volume_at(&mut c, rec(2), |v| v.cur_volume = 0.5);
        assert_eq!(c.bus.read32(rec(2) + 4), 0.5f32.to_bits());
        // Live: the typed record, not the stale bytes.
        c.object::<SsxAudio>(AT).sound_volume[3].applied_volume = 0.75;
        assert_eq!(read_volume_at(&mut c, rec(3), |v| v.applied_volume), 0.75);
        with_volume_at(&mut c, rec(4), |v| v.set_volume = 2.0);
        assert_eq!(
            c.live_object::<SsxAudio>(AT).unwrap().sound_volume[4].set_volume,
            2.0
        );
        // Not one of the 11 (or not aligned): a view.
        c.bus.write32(rec(11), 7.0f32.to_bits());
        assert_eq!(read_volume_at(&mut c, rec(11), |v| v.set_volume), 7.0);
        c.bus.write32(rec(1) + 4, 9.0f32.to_bits());
        assert_eq!(read_volume_at(&mut c, rec(1) + 4, |v| v.set_volume), 9.0);
        // gSSXAudio unset: a view.
        c.bus.write32(0x0020_0000 + GP_SSX_AUDIO as u32, 0);
        c.bus.write32(0x30_0000, 3.0f32.to_bits());
        assert_eq!(read_volume_at(&mut c, 0x30_0000, |v| v.set_volume), 3.0);
    }

    #[test]
    fn the_audio_vbase_follows_the_word() {
        let mut c = Cpu::detached();
        c.bus.write32(AT + SsxAudio::STREAM_SYS_VBASE, 0x1111);
        assert_eq!(audio_vbase(&mut c, AT, SsxAudio::STREAM_SYS_VBASE), 0x1111);
        crate::vbase::adopt_vbases(&mut c, AT, &crate::vbase::audio_vbase_offsets());
        crate::vbase::set_vbase(&mut c, AT + SsxAudio::OPTS_VBASE, 0x2222);
        assert_eq!(audio_vbase(&mut c, AT, SsxAudio::OPTS_VBASE), 0x2222);
    }

    #[test]
    fn a_store_leaves_the_guest_bytes_alone() {
        let mut c = Cpu::detached();
        let mut a = SsxAudio::load(&mut c.bus, AT);
        a.music_state = 7;
        a.sound_volume[3].applied_volume = 0.5;
        // String code fills a name and a virtual call's vptr meanwhile.
        c.bus.write32(AT + SsxAudio::MUSIC_SONG_NAME, 0x6162_6364);
        c.bus.write32(AT + SsxAudio::MUSIC_SYS_VPTR, 0x0048_0000);
        a.store(&mut c.bus, AT);
        assert_eq!(c.bus.read32(AT + MUSIC_SYS + 0x41c), 7);
        assert_eq!(c.bus.read32(AT + 0x62bc + 3 * 0x10 + 0xc), 0.5f32.to_bits());
        assert_eq!(c.bus.read32(AT + SsxAudio::MUSIC_SONG_NAME), 0x6162_6364);
        assert_eq!(c.bus.read32(AT + SsxAudio::MUSIC_SYS_VPTR), 0x0048_0000);
    }

    #[test]
    fn the_sound_manager_view_reads_and_writes_the_bytes() {
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x8, 2);
        c.bus.write32(AT + 0xc + 31 * 0x18 + 0x14, 30);
        let (group, next) =
            read_ps2_sound_manager(&mut c, AT, |m| (m.mode_group, m.nodes[31].next));
        assert_eq!((group, next), (2, 30));
        with_ps2_sound_manager(&mut c, AT, |m| m.mem_load_limited = 1);
        assert_eq!(c.bus.read32(AT + 0x31c), 1);
    }
}

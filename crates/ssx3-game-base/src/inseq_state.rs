//! The in-game sequence player (`cInSeq`, tag "InSeq", 0x20) and the objects that live in its
//! private heap (tag "InSeqHeap", 0x4000), as typed state (`docs/plans/typed-state.md`).
//!
//! `cInSeq` (`include/inseq/inseq.h`) is allocated by `cBXScriptEngine::SetupBXEngine` and built
//! by `InSeq_ctor` (0x272788). It embeds the first-fit heap (`cScriptHeap`, at `+0x8`) over the
//! engine's "InSeqHeap" buffer; everything else here is carved out of that buffer:
//!
//! | object | C++ | size | Rust names in `ssx3-game-replay` |
//! |---|---|---|---|
//! | [`InSeq`] | `cInSeq` | 0x20 | `POOL_*` (`replaycache_6.rs`), `SEQ_*` (`replaycache.rs`) |
//! | [`ScriptMainNode`] | `tScriptMainNode` | 0x58 | `ITEM_*`, `SLOT_*` |
//! | [`ScriptPlayerMain`] (node `+0x8`) | `cScriptPlayerMain` | 0x48 | "instance", `IS_*` |
//! | [`ScriptPlayerEntity`] | `cScriptPlayerEntity` | 0x3c | "channel", `CH_*` |
//! | [`ScriptChannelSpline`] | `cScriptPlayerChannelSpline` | 0x28 | `CurveTrack`, `TRK_*`/`CURVE_*`/`CT_*` |
//! | [`ScriptChannelObject`] | `cScriptPlayerChannelObject` | 0x28 | `RampTrack`, `RT_*`/`RAMP_*` |
//! | [`ScriptChannelBlock`] | `cScriptPlayerChannelBlock` | 0x2c | `SpanTrack`, `SPAN_*` |
//! | [`ScriptChannelEvent`] | `cScriptPlayerChannelEvent` | 0x28 | `EventTrack`, `EVENT_*` |
//! | [`BlockEntry`] | `tBlockEntry` | 0x1c | span record, `SN_*` |
//! | [`EventEntry`] | `tEventEntry` | 8 | event element |
//! | [`ObjectEntry`] | `tObjectEntry` | 0x24 | ramp record, `RN_*` |
//!
//! Old Rust names that say something else than the field: `POOL_TAG` (0x0) is
//! `mpCommInterface` (the engine's `cInSeqComm` at engine `+0x2ac`), and in `replaycache_6.rs`
//! `IS_PAUSE` (0x28) is `mCurrFrame`, `IS_STEP` (0x2c) `mNumPaused`, `IS_JUMP` (0x30)
//! `mScriptLength`, `IS_LENGTH` (0x34) `mJumpFrame`, `IS_FRAME` (0x38) `mNumSteps`, `IS_EXT`
//! (0x14) `mpDataHeader` (`replaycache.rs` names them right: `IS_POS`, `IS_PAUSES`, `IS_LENGTH`,
//! `IS_SEEK`, `IS_STEPS`). On the entity, `CH_LISTENER` (0x8) is `mpOwner` (the player),
//! `CH_TRACK` (0x1c) `mpSystemHeader`, `CH_TRACK_TABLE`/`CH_TRACKS` (0x24) `mpChannelPlayers`,
//! `CH_LISTENER_A`/`CH_PLAYER` (0x2c) `mpEntityComm`.
//!
//! **Allocation.** `InSeq_HeapAlloc(heap, size)` returns the bytes after an 8-byte free-block
//! header `{size, next}` (allocator metadata: stays raw). `InSeq_HeapNew(size, heap)`
//! (`operator new(size, cScriptHeap*)`) allocates `size + 4`, stores the heap pointer in the
//! first word (`kScriptHeapPointerSize`, the word at `0x4a3488`, is 4) and returns the bytes
//! after it: the channels. `InSeq_HeapNewArray` does the same for `new[]`, whose 0x10-byte
//! cookie (the count first) comes before the elements: the node pool and the entity arrays.
//! The entry arrays and the entity's channel-pointer table come straight from `HeapAlloc`.
//! Every object here is one typed object per element, keyed by its own address (no
//! `GuestArray`: they live in a sub-allocated block). `InSeq_HeapAlloc` forgets the objects in
//! the block it hands out (`c.forget_objects(p, size)`), `InSeq_HeapFree` writes back and drops
//! the objects in the block it takes back (`c.release_range(p, size)`).
//!
//! **What stays raw.** The free-block headers, the heap word before each `HeapNew` object, the
//! `new[]` cookies, the channel-pointer tables (`mpChannelPlayers`), and in each channel its
//! first word (the empty `cScriptMemOp` base) and its vptr (`+0x4`: the virtual calls read it,
//! the destructors write it): the channel structs skip `0x0..0x8`. The word at `+0x0` of a node
//! and of an entity (retail-only, never accessed) is skipped too. The script data the pointers
//! lead to (headers, keys) is loaded data, out of scope.
//!
//! Adopt `InSeq` and the pool nodes in `InSeq_ctor` (after the pool `new[]`), an entity array
//! after `InSeq_InstanceSetup`'s `new[]` (each element), a channel after its constructor, the
//! entries after their array's `HeapAlloc`. Readers are keyed by address: the typed object when
//! one lives there, else the guest words; they never adopt.

use ssx3_ee_rt::Cpu;

/// `cInSeq::mHeap`: the heap is always this far into the `InSeq` (the only `cScriptHeap`).
pub const IN_SEQ_HEAP: u32 = 0x8;
/// `tScriptMainNode::script`: the player is this far into its node.
pub const NODE_PLAYER: u32 = 0x8;
/// The `new[]` cookie in front of the node pool and of an entity array (the count first).
pub const ARRAY_COOKIE: u32 = 0x10;
/// `kScriptHeapPointerSize`: the heap pointer `InSeq_HeapNew` puts before each object.
pub const HEAP_POINTER_SIZE: u32 = 4;
/// A free block's header `{size, next}` before the bytes `InSeq_HeapAlloc` returns (raw).
pub const FREE_BLOCK_HEADER: u32 = 8;
/// `tFreeBlock::size` and `::pNext`.
pub const FREE_BLOCK_SIZE: u32 = 0x0;
pub const FREE_BLOCK_NEXT: u32 = 0x4;

/// The channel vtables (`cScriptPlayerChannel*_vtbl`), at a channel's `+0x4`.
pub const SPLINE_VTABLE: u32 = 0x0048_1a10;
pub const OBJECT_VTABLE: u32 = 0x0048_18f0;
pub const BLOCK_VTABLE: u32 = 0x0048_19b0;
pub const EVENT_VTABLE: u32 = 0x0048_1950;
/// A channel's vptr.
pub const CHANNEL_VPTR: u32 = 0x4;

/// `eScriptPlayState` (`ScriptPlayerMain::play_state`).
pub const PLAY_STOPPED: i32 = 0;
pub const PLAY_PENDING: i32 = 1;
pub const PLAY_EXECUTING: i32 = 2;
pub const PLAY_PLAYING: i32 = 3;
pub const PLAY_ENDING: i32 = 4;

ssx3_ee_rt::guest_record! {
    /// `cScriptHeap` (0xc), embedded in [`InSeq`] at `+0x8`.
    pub struct ScriptHeap: 0xc {
        0x0 =>
            /// `mpHeap`: the buffer.
            pub heap: u32,
        0x4 =>
            /// `mHeapSize`.
            pub heap_size: i32,
        0x8 =>
            /// `mpTopFreeBlock`: the head of the address-ordered free list (old `HEAP_FREE_LIST`).
            pub top_free_block: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cInSeq`.
    pub struct InSeq: 0x20 {
        0x00 =>
            /// `mpCommInterface`: the engine's `cInSeqComm` (engine `+0x2ac`; old `POOL_TAG`).
            pub comm_interface: u32,
        0x04 =>
            /// `mMaxScripts`: the nodes in the pool.
            pub max_scripts: u32,
        0x08 =>
            /// `mHeap`.
            pub heap: ScriptHeap,
        0x14 =>
            /// `mpScriptHeap`: the node pool (`max_scripts` x 0x58).
            pub script_heap: u32,
        0x18 =>
            /// `mpScriptUnused`: the free list of nodes.
            pub script_unused: u32,
        0x1c =>
            /// `mpScriptUsed`: the playing list.
            pub script_used: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `cScriptPlayerMain` (0x48): the player of one script, at `+0x8` of its node.
    pub struct ScriptPlayerMain: 0x48 {
        0x00 =>
            /// `mID`: the player id (-1 idle).
            pub id: i32,
        0x04 =>
            /// `mpData`: the script data (0 idle).
            pub data: u32,
        0x08 =>
            /// `mpManager`: the `InSeq` (its heap at `+0x8`).
            pub manager: u32,
        0x0c =>
            /// `mpUserData`.
            pub user_data: u32,
        0x10 =>
            /// `mpSystemHeader`: the script header (`numEntities` in its byte `+1`).
            pub system_header: u32,
        0x14 =>
            /// `mpDataHeader`: header `+0xc` when the header is 13 bytes or more.
            pub data_header: u32,
        0x18 =>
            /// `mpEntityPlayers`: the entity array (0x3c each).
            pub entity_players: u32,
        0x1c =>
            /// `mLoopScript`.
            pub loop_script: i32,
        0x20 =>
            /// `mPlayState`: `PLAY_*`.
            pub play_state: i32,
        0x24 =>
            /// `mPlaySpeed`.
            pub play_speed: f32,
        0x28 =>
            /// `mCurrFrame`.
            pub curr_frame: f32,
        0x2c =>
            /// `mNumPaused`.
            pub num_paused: i32,
        0x30 =>
            /// `mScriptLength`: the cached longest entity, -1 unknown.
            pub script_length: i32,
        0x34 =>
            /// `mJumpFrame`: -1 none.
            pub jump_frame: i32,
        0x38 =>
            /// `mNumSteps`.
            pub num_steps: i32,
        0x3c =>
            /// `mEntityUpdateInProgress`.
            pub entity_update_in_progress: i32,
        0x40 =>
            /// `mDoStopInEntityUpdate`.
            pub do_stop_in_entity_update: i32,
        0x44 =>
            /// `mpPreviewCommInterface`.
            pub preview_comm_interface: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tScriptMainNode`: one slot of the pool, a player and the list links.
    pub struct ScriptMainNode: 0x58 {
        0x04 =>
            /// `index`: the player id the node answers to.
            pub index: i32,
        0x08 =>
            /// `script`.
            pub player: ScriptPlayerMain,
        0x50 =>
            /// `pNext`.
            pub next: u32,
        0x54 =>
            /// `pPrev`.
            pub prev: u32,
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptPlayerEntity`: one entity of a script (an element of `entity_players`).
    pub struct ScriptPlayerEntity: 0x3c {
        0x04 =>
            /// `mpData`: the entity's script data (0 idle).
            pub data: u32,
        0x08 =>
            /// `mpOwner`: the `ScriptPlayerMain`.
            pub owner: u32,
        0x0c =>
            /// `mpUserData`.
            pub user_data: u32,
        0x10 =>
            /// `mpBlockHeader`.
            pub block_header: u32,
        0x14 =>
            /// `mpVariationTable`.
            pub variation_table: u32,
        0x18 =>
            /// `mCurrVariation`.
            pub curr_variation: i32,
        0x1c =>
            /// `mpSystemHeader`: the variation header (channels in byte `+2`, type in `+3`,
            /// frames at `+4`).
            pub system_header: u32,
        0x20 =>
            /// `mpHeader`: the custom header, 0 for none.
            pub header: u32,
        0x24 =>
            /// `mpChannelPlayers`: the channel-pointer table (raw words, from the heap).
            pub channel_players: u32,
        0x28 =>
            /// `mIsPlaying`.
            pub is_playing: i32,
        0x2c =>
            /// `mpEntityComm`: the `cInSeqCommEntity` (a guest object with a vptr).
            pub entity_comm: u32,
        0x30 =>
            /// `mSetupScriptHasKeysLeft`.
            pub setup_script_has_keys_left: i32,
        0x34 =>
            /// `mSetupScriptInitialEventBits`.
            pub setup_script_initial_event_bits: i32,
        0x38 =>
            /// `mWaitingPlayExec`.
            pub waiting_play_exec: i32,
    }
    skip [(0x0, 4)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptPlayerChannelSpline` (kind 0; old `CurveTrack`).
    pub struct ScriptChannelSpline: 0x28 {
        0x08 =>
            /// `mpData`: 0 when not playing.
            pub data: u32,
        0x0c =>
            /// `mpOwner`: the entity.
            pub owner: u32,
        0x10 =>
            /// `mpHeader`: the key count word first.
            pub header: u32,
        0x14 =>
            /// `mpCurrKey`.
            pub curr_key: u32,
        0x18 =>
            /// `mCurrKeyIndex`.
            pub curr_key_index: u32,
        0x1c =>
            /// `mCurrKeyValue` (`GetValue` returns its address).
            pub curr_key_value: f32,
        0x20 =>
            /// `mpCurrKeyCustom` (`GetCustom`, `_v05`).
            pub curr_key_custom: u32,
        0x24 =>
            /// `mpNextKey`: 0 at the last key.
            pub next_key: u32,
    }
    skip [(0x0, 8)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptPlayerChannelObject` (kind 1; old `RampTrack`).
    pub struct ScriptChannelObject: 0x28 {
        0x08 =>
            /// `mpData`: 0 when not playing.
            pub data: u32,
        0x0c =>
            /// `mpOwner`: the entity.
            pub owner: u32,
        0x10 =>
            /// `mpHeader`: key count (`u16`), object count (`u16`).
            pub header: u32,
        0x14 =>
            /// `mpNextKey`.
            pub next_key: u32,
        0x18 =>
            /// `mNextKeyIndex`.
            pub next_key_index: i32,
        0x1c =>
            /// `mpObjectArray`: header count x [`ObjectEntry`].
            pub object_array: u32,
        0x20 =>
            /// `mpActiveObjectList` (`GetCustom`, `_v05`).
            pub active_object_list: u32,
        0x24 =>
            /// `mNumActiveObjects` (`GetValue` returns its address).
            pub num_active_objects: i32,
    }
    skip [(0x0, 8)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptPlayerChannelBlock` (kind 2; old `SpanTrack`).
    pub struct ScriptChannelBlock: 0x2c {
        0x08 =>
            /// `mpData`: 0 when not playing.
            pub data: u32,
        0x0c =>
            /// `mpOwner`: the entity.
            pub owner: u32,
        0x10 =>
            /// `mpHeader`: key count (`u16`), block count (`u16`).
            pub header: u32,
        0x14 =>
            /// `mpNextKey`.
            pub next_key: u32,
        0x18 =>
            /// `mNextKeyIndex`.
            pub next_key_index: i32,
        0x1c =>
            /// `mpDataArray`: no retail access (the constructor clears it).
            pub data_array: u32,
        0x20 =>
            /// `mpBlockArray`: header count x [`BlockEntry`].
            pub block_array: u32,
        0x24 =>
            /// `mpActiveBlockList` (`GetCustom`, `_v05`).
            pub active_block_list: u32,
        0x28 =>
            /// `mNumActiveBlocks` (`GetValue` returns its address).
            pub num_active_blocks: i32,
    }
    skip [(0x0, 8)]
}

ssx3_ee_rt::guest_struct! {
    /// `cScriptPlayerChannelEvent` (kind 3; old `EventTrack`).
    pub struct ScriptChannelEvent: 0x28 {
        0x08 =>
            /// `mpData`: 0 when not playing.
            pub data: u32,
        0x0c =>
            /// `mpOwner`: the entity.
            pub owner: u32,
        0x10 =>
            /// `mpHeader`: key count (`u16`), most simultaneous events (`u16`).
            pub header: u32,
        0x14 =>
            /// `mpNextKey`.
            pub next_key: u32,
        0x18 =>
            /// `mNextKeyIndex`.
            pub next_key_index: i32,
        0x1c =>
            /// `mpEventArray`: header count x [`EventEntry`] (`GetCustom`, `_v05`).
            pub event_array: u32,
        0x20 =>
            /// `mNumActiveEvents` (`GetValue` returns its address).
            pub num_active_events: i32,
        0x24 =>
            /// `mEventFrame` (old `EVENT_PENDING`).
            pub event_frame: f32,
    }
    skip [(0x0, 8)]
}

ssx3_ee_rt::guest_struct! {
    /// `tBlockEntry`: an active block (its `tInSeqBlock data` flattened).
    pub struct BlockEntry: 0x1c {
        0x00 =>
            /// `data.value`: the key's `enumVal`.
            pub value: i32,
        0x04 =>
            /// `data.track`.
            pub track: i32,
        0x08 =>
            /// `data.scriptStartFrame`.
            pub script_start_frame: i32,
        0x0c =>
            /// `data.scriptEndFrame` (old `SN_END`).
            pub script_end_frame: i32,
        0x10 =>
            /// `data.overlapInFrames`.
            pub overlap_in_frames: u32,
        0x14 =>
            /// `pCustom`: key `+0x10` or 0.
            pub custom: u32,
        0x18 =>
            /// `pNext`: the active list (old `SN_NEXT`).
            pub next: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tEventEntry`: an event fired this frame.
    pub struct EventEntry: 0x8 {
        0x0 =>
            /// `eventID`: the key's `enumVal`.
            pub event_id: i32,
        0x4 =>
            /// `pCustom`: key `+0x8` or 0.
            pub custom: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tObjectEntry`: an active object (its `tInSeqObject data` flattened).
    pub struct ObjectEntry: 0x24 {
        0x00 =>
            /// `data.objectID`.
            pub object_id: i32,
        0x04 =>
            /// `data.scriptStartFrame`.
            pub script_start_frame: i32,
        0x08 =>
            /// `data.scriptEndFrame` (old `RN_END`).
            pub script_end_frame: i32,
        0x0c =>
            /// `data.trackIndex`.
            pub track_index: i32,
        0x10 =>
            /// `data.currObjectFrame` (old `RN_VALUE`).
            pub curr_object_frame: f32,
        0x14 =>
            /// `data.playRate` (old `RN_SPEED`).
            pub play_rate: f32,
        0x18 =>
            /// `data.blendInFrames`.
            pub blend_in_frames: u32,
        0x1c =>
            /// `pCustom`.
            pub custom: u32,
        0x20 =>
            /// `pNext`: the active list (old `RN_NEXT`).
            pub next: u32,
    }
}

/// `adopt_*`, `read_*` and `with_*` of one type keyed by its own address.
macro_rules! access {
    ($ty:ident, $adopt:ident, $read:ident, $with:ident, $what:literal) => {
        #[doc = concat!("Adopt the ", $what, " at `at` (at its creator).")]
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
    InSeq,
    adopt_in_seq,
    read_in_seq,
    with_in_seq,
    "sequence player"
);
access!(
    ScriptMainNode,
    adopt_script_main_node,
    read_script_main_node,
    with_script_main_node,
    "pool node"
);
access!(
    ScriptPlayerEntity,
    adopt_script_player_entity,
    read_script_player_entity,
    with_script_player_entity,
    "script entity"
);
access!(
    ScriptChannelSpline,
    adopt_channel_spline,
    read_channel_spline,
    with_channel_spline,
    "spline channel"
);
access!(
    ScriptChannelObject,
    adopt_channel_object,
    read_channel_object,
    with_channel_object,
    "object channel"
);
access!(
    ScriptChannelBlock,
    adopt_channel_block,
    read_channel_block,
    with_channel_block,
    "block channel"
);
access!(
    ScriptChannelEvent,
    adopt_channel_event,
    read_channel_event,
    with_channel_event,
    "event channel"
);
access!(
    BlockEntry,
    adopt_block_entry,
    read_block_entry,
    with_block_entry,
    "block entry"
);
access!(
    EventEntry,
    adopt_event_entry,
    read_event_entry,
    with_event_entry,
    "event entry"
);
access!(
    ObjectEntry,
    adopt_object_entry,
    read_object_entry,
    with_object_entry,
    "object entry"
);

/// Read the heap at `heap` (always `InSeq + 0x8`: the `InSeq` there, typed when live, else the
/// guest words).
pub fn read_script_heap<R>(c: &mut Cpu, heap: u32, f: impl FnOnce(&ScriptHeap) -> R) -> R {
    read_in_seq(c, heap.wrapping_sub(IN_SEQ_HEAP), |s| f(&s.heap))
}

/// Change the heap at `heap` (always `InSeq + 0x8`).
pub fn with_script_heap<R>(c: &mut Cpu, heap: u32, f: impl FnOnce(&mut ScriptHeap) -> R) -> R {
    with_in_seq(c, heap.wrapping_sub(IN_SEQ_HEAP), |s| f(&mut s.heap))
}

/// Read the player at `player` (always its node `+0x8`: the node there, typed when live, else
/// the guest words).
pub fn read_script_player<R>(
    c: &mut Cpu,
    player: u32,
    f: impl FnOnce(&ScriptPlayerMain) -> R,
) -> R {
    read_script_main_node(c, player.wrapping_sub(NODE_PLAYER), |n| f(&n.player))
}

/// Change the player at `player` (always its node `+0x8`).
pub fn with_script_player<R>(
    c: &mut Cpu,
    player: u32,
    f: impl FnOnce(&mut ScriptPlayerMain) -> R,
) -> R {
    with_script_main_node(c, player.wrapping_sub(NODE_PLAYER), |n| f(&mut n.player))
}

/// The four channel kinds (`eChannelType`, `GetType()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Spline = 0,
    Object = 1,
    Block = 2,
    Event = 3,
}

impl ChannelKind {
    /// The kind of a channel by its vptr (none for any other word).
    pub fn from_vtable(vptr: u32) -> Option<ChannelKind> {
        match vptr {
            SPLINE_VTABLE => Some(ChannelKind::Spline),
            OBJECT_VTABLE => Some(ChannelKind::Object),
            BLOCK_VTABLE => Some(ChannelKind::Block),
            EVENT_VTABLE => Some(ChannelKind::Event),
            _ => None,
        }
    }

    /// The bytes `cScriptPlayerEntity::SetupPlay` allocates for one.
    pub fn size(self) -> u32 {
        match self {
            ChannelKind::Spline => ScriptChannelSpline::SIZE,
            ChannelKind::Object => ScriptChannelObject::SIZE,
            ChannelKind::Block => ScriptChannelBlock::SIZE,
            ChannelKind::Event => ScriptChannelEvent::SIZE,
        }
    }
}

/// The fields every channel kind has at the same offsets (`mpData`, `mpOwner`), for code that
/// holds a channel of unknown kind: from the typed object of whichever kind lives at `at`, else
/// the guest words.
pub fn read_channel_base(c: &mut Cpu, at: u32) -> (u32, u32) {
    if c.live_object::<ScriptChannelSpline>(at).is_some() {
        return read_channel_spline(c, at, |t| (t.data, t.owner));
    }
    if c.live_object::<ScriptChannelObject>(at).is_some() {
        return read_channel_object(c, at, |t| (t.data, t.owner));
    }
    if c.live_object::<ScriptChannelBlock>(at).is_some() {
        return read_channel_block(c, at, |t| (t.data, t.owner));
    }
    if c.live_object::<ScriptChannelEvent>(at).is_some() {
        return read_channel_event(c, at, |t| (t.data, t.owner));
    }
    // Not typed yet: every kind keeps the two words at the same offsets.
    read_channel_spline(c, at, |t| (t.data, t.owner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::GuestObject;

    const AT: u32 = 0x0010_0000;
    const NODE: u32 = 0x0010_1000;

    /// `n` bytes of distinct nonzero words (`tag` in the top byte, the word index below).
    fn words(n: u32, tag: u32) -> Vec<u8> {
        (0..n.div_ceil(4))
            .flat_map(|i| ((tag << 24) | (i + 1)).to_le_bytes())
            .take(n as usize)
            .collect()
    }

    /// Load `T` from distinct words, clear the block, store: the bytes in `written` come back,
    /// every other byte (the skips) is left as cleared.
    fn round_trip<T: GuestObject>(len: u32, written: &[(u32, u32)]) {
        let mut c = Cpu::detached();
        let bytes = words(len, 0x5a);
        c.bus.write_bytes(AT, &bytes);
        let v = T::load(&mut c.bus, AT);
        c.bus.write_bytes(AT, &vec![0; len as usize]);
        v.store(&mut c.bus, AT);
        let out = c.bus.read_bytes(AT, len as usize);
        for (i, (&got, &orig)) in out.iter().zip(&bytes).enumerate() {
            let i = i as u32;
            let w = written.iter().any(|&(o, n)| (o..o + n).contains(&i));
            assert_eq!(got, if w { orig } else { 0 }, "byte {i:#x}");
        }
    }

    #[test]
    fn layout() {
        InSeq::check_layout();
        ScriptMainNode::check_layout();
        ScriptPlayerEntity::check_layout();
        ScriptChannelSpline::check_layout();
        ScriptChannelObject::check_layout();
        ScriptChannelBlock::check_layout();
        ScriptChannelEvent::check_layout();
        BlockEntry::check_layout();
        EventEntry::check_layout();
        ObjectEntry::check_layout();
        assert_eq!(InSeq::SIZE, 0x20);
        assert_eq!(ScriptMainNode::SIZE, 0x58);
        assert_eq!(ScriptPlayerEntity::SIZE, 0x3c);
        assert_eq!(ScriptChannelSpline::SIZE, 0x28);
        assert_eq!(ScriptChannelObject::SIZE, 0x28);
        assert_eq!(ScriptChannelBlock::SIZE, 0x2c);
        assert_eq!(ScriptChannelEvent::SIZE, 0x28);
        assert_eq!(BlockEntry::SIZE, 0x1c);
        assert_eq!(EventEntry::SIZE, 8);
        assert_eq!(ObjectEntry::SIZE, 0x24);
        // The player record fills the node from +0x8 to the links.
        assert_eq!(NODE_PLAYER + 0x48, 0x50);
        assert_eq!(ChannelKind::Block.size(), 0x2c);
    }

    #[test]
    fn in_seq_round_trips() {
        round_trip::<InSeq>(0x20, &[(0, 0x20)]);
    }

    #[test]
    fn script_main_node_round_trips() {
        round_trip::<ScriptMainNode>(0x58, &[(4, 0x54)]);
    }

    #[test]
    fn script_player_entity_round_trips() {
        round_trip::<ScriptPlayerEntity>(0x3c, &[(4, 0x38)]);
    }

    #[test]
    fn channel_spline_round_trips() {
        round_trip::<ScriptChannelSpline>(0x28, &[(8, 0x20)]);
    }

    #[test]
    fn channel_object_round_trips() {
        round_trip::<ScriptChannelObject>(0x28, &[(8, 0x20)]);
    }

    #[test]
    fn channel_block_round_trips() {
        round_trip::<ScriptChannelBlock>(0x2c, &[(8, 0x24)]);
    }

    #[test]
    fn channel_event_round_trips() {
        round_trip::<ScriptChannelEvent>(0x28, &[(8, 0x20)]);
    }

    #[test]
    fn block_entry_round_trips() {
        round_trip::<BlockEntry>(0x1c, &[(0, 0x1c)]);
    }

    #[test]
    fn event_entry_round_trips() {
        round_trip::<EventEntry>(8, &[(0, 8)]);
    }

    #[test]
    fn object_entry_round_trips() {
        round_trip::<ObjectEntry>(0x24, &[(0, 0x24)]);
    }

    /// The fields sit at the old offsets (`IS_*`, `SLOT_*`, `POOL_*`, `HEAP_FREE_LIST`).
    #[test]
    fn fields_read_the_old_offsets() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(AT, &words(0x20, 0x11));
        c.bus.write_bytes(NODE, &words(0x58, 0x22));
        let w = |c: &mut Cpu, a: u32| c.bus.read32(a);
        let (seq_free, seq_live, free_list) = (
            w(&mut c, AT + 0x18),
            w(&mut c, AT + 0x1c),
            w(&mut c, AT + 0x10),
        );
        assert_eq!(
            read_in_seq(&mut c, AT, |s| (s.script_unused, s.script_used)),
            (seq_free, seq_live)
        );
        assert_eq!(
            read_script_heap(&mut c, AT + IN_SEQ_HEAP, |h| h.top_free_block),
            free_list
        );
        let player = NODE + NODE_PLAYER;
        let (state, speed, length, steps, listener) = (
            w(&mut c, player + 0x20),
            w(&mut c, player + 0x24),
            w(&mut c, player + 0x30),
            w(&mut c, player + 0x38),
            w(&mut c, player + 0x44),
        );
        assert_eq!(
            read_script_player(&mut c, player, |p| (
                p.play_state as u32,
                p.play_speed.to_bits(),
                p.script_length as u32,
                p.num_steps as u32,
                p.preview_comm_interface
            )),
            (state, speed, length, steps, listener)
        );
        let (index, next, prev) = (
            w(&mut c, NODE + 4),
            w(&mut c, NODE + 0x50),
            w(&mut c, NODE + 0x54),
        );
        assert_eq!(
            read_script_main_node(&mut c, NODE, |n| (n.index as u32, n.next, n.prev)),
            (index, next, prev)
        );
    }

    /// A live node takes changes through the player's own address and writes them back when
    /// the heap takes its block back; the skipped word stays as raw code has it.
    #[test]
    fn a_live_node_writes_back_on_release() {
        let mut c = Cpu::detached();
        let bytes = words(0x58, 0x33);
        c.bus.write_bytes(NODE, &bytes);
        let mut expect = bytes;
        adopt_script_main_node(&mut c, NODE).next = 0x1234;
        with_script_player(&mut c, NODE + NODE_PLAYER, |p| p.jump_frame = -1);
        assert_eq!(
            read_script_player(&mut c, NODE + NODE_PLAYER, |p| p.jump_frame),
            -1
        );
        c.bus.write32(NODE, 0xdead_beef);
        expect[..4].copy_from_slice(&0xdead_beefu32.to_le_bytes());
        expect[0x50..0x54].copy_from_slice(&0x1234u32.to_le_bytes());
        expect[0x3c..0x40].copy_from_slice(&(-1i32).to_le_bytes());
        c.release_range(NODE, 0x58);
        assert_eq!(c.bus.read_bytes(NODE, 0x58), expect);
        // Without a live object a view writes through at once.
        with_script_heap(&mut c, AT + IN_SEQ_HEAP, |h| h.top_free_block = 0x4321);
        assert_eq!(c.bus.read32(AT + 0x10), 0x4321);
    }

    /// The heap word and the vptr are never typed: a destructor's vptr store survives the
    /// write-back; the base fields read the same whatever kind lives there.
    #[test]
    fn a_channel_leaves_its_first_words_alone() {
        let mut c = Cpu::detached();
        let bytes = words(0x2c, 0x44);
        c.bus.write_bytes(AT, &bytes);
        let (data, owner) = (c.bus.read32(AT + 8), c.bus.read32(AT + 0xc));
        assert_eq!(read_channel_base(&mut c, AT), (data, owner));
        adopt_channel_block(&mut c, AT).num_active_blocks = 3;
        with_channel_block(&mut c, AT, |t| t.owner = 0x5555);
        assert_eq!(read_channel_base(&mut c, AT), (data, 0x5555));
        c.bus.write32(AT + CHANNEL_VPTR, BLOCK_VTABLE);
        let mut expect = bytes;
        expect[4..8].copy_from_slice(&BLOCK_VTABLE.to_le_bytes());
        expect[0xc..0x10].copy_from_slice(&0x5555u32.to_le_bytes());
        expect[0x28..0x2c].copy_from_slice(&3i32.to_le_bytes());
        c.release_range(AT, 0x2c);
        assert_eq!(c.bus.read_bytes(AT, 0x2c), expect);
        assert_eq!(
            ChannelKind::from_vtable(c.bus.read32(AT + CHANNEL_VPTR)),
            Some(ChannelKind::Block)
        );
        assert_eq!(ChannelKind::from_vtable(0), None);
    }

    /// Entries are one object per element: two neighbours stay apart.
    #[test]
    fn entries_are_one_object_each() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(AT, &words(0x48, 0x55));
        let second = AT + ObjectEntry::SIZE;
        adopt_object_entry(&mut c, AT).next = second;
        with_object_entry(&mut c, second, |e| e.play_rate = 1.0);
        assert_eq!(read_object_entry(&mut c, AT, |e| e.next), second);
        c.release_range(AT, 0x48);
        assert_eq!(c.bus.read32(AT + 0x20), second);
        assert_eq!(c.bus.read32(second + 0x14), 1.0f32.to_bits());
        with_event_entry(&mut c, AT, |e| e.event_id = 7);
        assert_eq!(read_event_entry(&mut c, AT, |e| e.event_id), 7);
        with_block_entry(&mut c, AT, |e| e.script_end_frame = 9);
        assert_eq!(c.bus.read32(AT + 0xc), 9);
    }
}

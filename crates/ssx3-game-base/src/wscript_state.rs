//! The world-script state as typed state (`docs/plans/typed-state.md`, issue #407): the manager
//! `cWScriptMan` (tag "WScriptMan", 0x498, the word at `gp+0xce8`), the objects embedded in it
//! (`tMissionMenuQueue`, the three `cProcessList`s, `cCollectPool`), the processes, missions and
//! tasks (tags "WScriptProcess", "WScriptMission", "WScriptTasks"), the cache entries (tag
//! "tWScriptCache") and the cache header `cWScriptCache` (moved here from `ssx3-game-world`,
//! which re-exports it as `ssx3_game_world::wscriptcache::WScriptCache`).
//!
//! Every type is keyed by its guest address. The readers sit in wscript, world, main, fe, seg and
//! misc; the creators adopt (`adopt_*`), everyone else reads and changes through `read_*` and
//! `with_*`, which use the typed object when one lives at the address and the guest bytes
//! otherwise (a fixture's block), and never adopt.
//!
//! | object | creator (adopts) | freed by |
//! |---|---|---|
//! | [`WScriptMan`] and its embedded objects | `WScriptMan_ctor` (0x3087d0), first statement ([`adopt_wscript_man_with_parts`]) | `WScriptMan_dtor` and the free (`free_block` drops the manager and every embedded object) |
//! | [`WScriptProcess`] | `cWScriptProcess_ctor` (0x307598) | `cWScriptProcess_dtor`, the free |
//! | [`WScriptMissionPart`] | `cWScriptMission_ctor`, after the process constructor | `cWScriptMission_dtor`, the free |
//! | [`WScriptTask`] | `cWScriptTask_ctor` (0x308228), once per record | the process's `delete[]` of the array |
//! | [`WScriptCacheEntry`] | `tWScriptCache_ctor` (0x3aca50), per entry | the array free |
//!
//! The embedded objects are their own typed objects at their own addresses (the manager's
//! `skip` ranges): [`MissionMenuQueue`] at `man+0x1c4`, [`ProcessList`] at `man+0x2b4/0x2b8/
//! 0x2bc`, [`CollectPool`] at `man+0x2c0`. A mission is a process with a tail: the
//! [`WScriptProcess`] and the [`WScriptMissionPart`] (partial: only `0x60..0x78`) live at the same
//! address, in two tables, and flush in either order to the same bytes.
//!
//! What stays guest: the vptrs (manager `0x494`, process `0x5c`, task `0x40`: virtual calls read
//! them; each struct skips its vptr), the task array's count cookie (block `+0`, tasks from
//! `+0x10`), the cache entry array's cookie (`cWScriptCache_Alloc` reads `old - 0x10`,
//! `delete[]`), the Luno tables (`cLunoTable`, typed elsewhere) and the script images
//! (`script_header`).
//!
//! Old names: `WM_RIDER`/`MANAGER_BEING` = `being` (0x0); `WM_HUD_TARGET` =
//! `mission_height_enable`, `WM_HUD_HANDLE` = `mission_height_inst_id`, `WM_HUD_PLAYER` =
//! `mission_height_being`; `WM_PENDING_FLAG`/`WM_PENDING_PAIR` = `mission_trick_enable`/
//! `mission_trick`; `WM_QUEUE_COUNT`/`WM_COMMAND_COUNT`/`WM_EVENT_COUNT` = `num_events`,
//! `WM_QUEUE`/`WM_EVENTS` = `events`; `WM_COMMAND_QUEUE` = [`WScriptMan::MENU_QUEUE`];
//! `WM_CACHE`/`WM_WORLD` = `world`; `WM_RUNNING_ID`/`WM_LOOKUP`/`WM_TRIGGER`/`MANAGER_INSTANCE` =
//! `inst`; `WM_SOURCE`/`MANAGER_COLLIDE` = `collide_info`; `WM_VOLUME`/`MANAGER_INTERSECT` =
//! `intersect_info`; `WM_TRICK`/`WM_EVENT_ARG` = `trick_def`; `WM_CURRENT_MISSION` =
//! `local_mission_id`; `WM_CURRENT_PROCESS` = `current_process`; `WM_OWNER_MISSION`/
//! `WM_SETUP_FLAG` = `current_task`; `WM_REQUEST` = `local_mission_cmd`; `WM_REQUEST_MISSION`/
//! `WM_MISSION` = `local_mission_cmd_id`; `WM_TABLES`/`WM_GLOBAL_TABLES` = `global_tables`;
//! `WM_COLLECT_SET` = [`WScriptMan::COLLECT_POOL`]. The list names differ between the old files:
//! `wscriptprocess.rs` calls `0x2b4` `WM_ADD_LIST` and `0x2bc` `WM_IDLE_LIST`, `wscriptman.rs`
//! calls them `WM_INACTIVE`/`WM_FRONT`; the C++ names (used here) are `IdleList` (0x2b4),
//! `ActiveList` (0x2b8), `AddList` (0x2bc). Cache entries: `WSCRIPT_ENTRY_TYPE` = `state`,
//! `WSCRIPT_ENTRY_OWNED` = `streamed`, `WSCRIPT_ENTRY_HANDLE` = `async_handle`,
//! `WSCRIPT_ENTRY_DATA` = `script_header`.

use ssx3_ee_rt::cpu::reg::GP;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_ee_rt::{Bus, Cpu, GuestObject};

/// The offset from `gp` of the word that holds the manager (`cWScriptMan::TheWScriptMan`,
/// 0x004a3dd8).
pub const GP_WSCRIPT_MAN: u32 = 0xce8;

/// The manager's address: the word at `gp+0xce8` (0 before `WScriptMan_ctor` ran).
pub fn the_wscript_man(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_add(GP_WSCRIPT_MAN);
    c.lw(at) as u32
}

ssx3_ee_rt::guest_record! {
    /// `tWScriptEvent`: one queued world-script event.
    pub struct WScriptEvent: 0xc {
        0x0 =>
            /// `EventId`: the type in the low halfword (`eWScriptEventType`, posted as
            /// `0x70000 + type`).
            pub event_id: u32,
        0x4 =>
            /// `Collide.InstId`: the instance resource id a collide event looks up.
            pub inst_id: u32,
        0x8 =>
            /// `unk_08` (the union's other word): the posts write 0.
            pub arg: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cWScriptMan` (with its base `cWScriptManState`, 0x000-0x28b).
    pub struct WScriptMan: 0x498 {
        0x000 =>
            /// `Being`: the rider the scripts run for.
            pub being: i32,
        0x004 =>
            /// `MissionPointsEnable`.
            pub mission_points_enable: i32,
        0x008 =>
            /// `MissionPoints`.
            pub mission_points: i32,
        0x00c =>
            /// `MissionPointsGoal`.
            pub mission_points_goal: i32,
        0x010 =>
            /// `MissionCountEnable`.
            pub mission_count_enable: i32,
        0x014 =>
            /// `MissionCount`.
            pub mission_count: i32,
        0x018 =>
            /// `MissionCountMax`.
            pub mission_count_max: i32,
        0x01c =>
            /// `MissionTicksEnable`.
            pub mission_ticks_enable: i32,
        0x020 =>
            /// `MissionTicks`: the mission clock.
            pub mission_ticks: i32,
        0x024 =>
            /// `MissionTicksDir`: the clock's direction (its sign).
            pub mission_ticks_dir: i32,
        0x028 =>
            /// `MissionHeightEnable`.
            pub mission_height_enable: i32,
        0x02c =>
            /// `MissionHeightInstId` (the ctor stores -1).
            pub mission_height_inst_id: u32,
        0x030 =>
            /// `MissionHeightBeing`: the rider whose height is shown.
            pub mission_height_being: i32,
        0x034 =>
            /// `MissionTrickEnable`.
            pub mission_trick_enable: i32,
        0x038 =>
            /// `MissionTrick`: a `tTrickNameDef` (8 bytes). The HUD hands `man+0x38` to
            /// `trick_build_name_value`: read the words here and pass a value, or a window.
            pub mission_trick: [u32; 2],
        0x040 =>
            /// `Events.NumEvents`.
            pub num_events: i32,
        0x044 =>
            /// `Events.Events`.
            pub events: [WScriptEvent; 32],
        0x28c =>
            /// `World`: the `cWorld`.
            pub world: u32,
        0x290 =>
            /// `Inst`: the instance record the running script is for.
            pub inst: u32,
        0x294 =>
            /// `CollideInfo`.
            pub collide_info: u32,
        0x298 =>
            /// `IntersectInfo`.
            pub intersect_info: u32,
        0x29c =>
            /// `TrickDef`.
            pub trick_def: u32,
        0x2a0 =>
            /// `LocalMissionId` (-1 for none).
            pub local_mission_id: u32,
        0x2a4 =>
            /// `CurrentProcess`.
            pub current_process: u32,
        0x2a8 =>
            /// `CurrentTask`.
            pub current_task: u32,
        0x2ac =>
            /// `LocalMissionCmd`: the pending request.
            pub local_mission_cmd: i32,
        0x2b0 =>
            /// `LocalMissionCmdId`: the mission it is for.
            pub local_mission_cmd_id: u32,
        0x3cc =>
            /// `GlobalTables`: the sections' Luno tables (pointers, by value).
            pub global_tables: [u32; 50],
    }
    // The menu queue, the three process lists and the collect pool are typed objects of their
    // own; the vptr stays a guest word (the virtual delete reads it).
    skip [(0x1c4, 0xc8), (0x2b4, 0xc), (0x2c0, 0x10c), (0x494, 4)]
}

impl WScriptMan {
    /// The embedded [`MissionMenuQueue`] (`MissionMenuQueue`).
    pub const MENU_QUEUE: u32 = 0x1c4;
    /// The embedded [`ProcessList`] `IdleList`.
    pub const IDLE_LIST: u32 = 0x2b4;
    /// The embedded [`ProcessList`] `ActiveList`.
    pub const ACTIVE_LIST: u32 = 0x2b8;
    /// The embedded [`ProcessList`] `AddList`.
    pub const ADD_LIST: u32 = 0x2bc;
    /// The embedded [`CollectPool`] (`CollectPools[0]`).
    pub const COLLECT_POOL: u32 = 0x2c0;
    /// The vptr (a guest word).
    pub const VPTR: u32 = 0x494;
    /// The event list (`Events`: the count, then the events).
    pub const EVENT_LIST: u32 = 0x40;
    /// The event list's size in bytes (`tWScriptEventList`, copied whole by `Update`).
    pub const EVENT_LIST_BYTES: usize = 0x184;
    /// The events the list holds.
    pub const MAX_EVENTS: usize = 32;
    /// The global tables.
    pub const GLOBAL_TABLES: usize = 50;

    /// The event list's guest bytes (`num_events`, then the 32 events), as `Update` copies them.
    pub fn event_list_bytes(&self) -> [u8; Self::EVENT_LIST_BYTES] {
        let mut b = [0u8; Self::EVENT_LIST_BYTES];
        GuestField::to_le(&self.num_events, &mut b[..4]);
        GuestField::to_le(&self.events, &mut b[4..]);
        b
    }
}

/// Adopt the manager at `at` (in `WScriptMan_ctor`, before its first store).
pub fn adopt_wscript_man(c: &mut Cpu, at: u32) -> &mut WScriptMan {
    c.object::<WScriptMan>(at)
}

/// Adopt the manager at `at` and every object embedded in it: the menu queue, the three process
/// lists and the collect pool (`WScriptMan_ctor`'s first statement).
pub fn adopt_wscript_man_with_parts(c: &mut Cpu, at: u32) -> &mut WScriptMan {
    adopt_menu_queue(c, at.wrapping_add(WScriptMan::MENU_QUEUE));
    for list in [
        WScriptMan::IDLE_LIST,
        WScriptMan::ACTIVE_LIST,
        WScriptMan::ADD_LIST,
    ] {
        adopt_process_list(c, at.wrapping_add(list));
    }
    adopt_collect_pool(c, at.wrapping_add(WScriptMan::COLLECT_POOL));
    adopt_wscript_man(c, at)
}

/// Read the manager at `at` (typed when live, else the guest words).
pub fn read_wscript_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WScriptMan) -> R) -> R {
    c.read_object(at, f)
}

/// Change the manager at `at` (typed when live, else the guest words).
pub fn with_wscript_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WScriptMan) -> R) -> R {
    c.with_view(at, f)
}

/// `TheWScriptMan->Inst`: the instance record the running script is for (the seg and misc
/// `WScriptFn_*` readers).
pub fn wscript_inst(c: &mut Cpu) -> u32 {
    let man = the_wscript_man(c);
    read_wscript_man(c, man, |m| m.inst)
}

/// `TheWScriptMan->Being`: the rider the scripts run for.
pub fn wscript_being(c: &mut Cpu) -> i32 {
    let man = the_wscript_man(c);
    read_wscript_man(c, man, |m| m.being)
}

ssx3_ee_rt::guest_record! {
    /// `tMissionMenuQueueEntry`.
    pub struct MenuQueueEntry: 0xc {
        0x0 =>
            /// `MissionId`.
            pub mission_id: u32,
        0x4 =>
            /// `Cmd`.
            pub cmd: i32,
        0x8 =>
            /// `Being`: the manager's `being` when the entry was added.
            pub being: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tMissionMenuQueue` (`man+0x1c4`): a ring of 16 mission commands.
    pub struct MissionMenuQueue: 0xc8 {
        0x0 =>
            /// `Current`: the read index.
            pub current: i32,
        0x4 =>
            /// `Next`: the write index.
            pub next: i32,
        0x8 =>
            /// `Queue`.
            pub queue: [MenuQueueEntry; 16],
    }
}

impl MissionMenuQueue {
    /// The entries the ring holds.
    pub const ENTRIES: usize = 16;
    /// The entries (`Queue`), from the queue's address.
    pub const QUEUE: u32 = 0x8;
}

/// Adopt the menu queue at `at` (`man+0x1c4`, in `WScriptMan_ctor`).
pub fn adopt_menu_queue(c: &mut Cpu, at: u32) -> &mut MissionMenuQueue {
    c.object::<MissionMenuQueue>(at)
}

/// Read the menu queue at `at` (typed when live, else the guest words).
pub fn read_menu_queue<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&MissionMenuQueue) -> R) -> R {
    c.read_object(at, f)
}

/// Change the menu queue at `at` (typed when live, else the guest words).
pub fn with_menu_queue<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut MissionMenuQueue) -> R) -> R {
    c.with_view(at, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cProcessList`: the head of a singly linked process list (linked by
    /// [`WScriptProcess::next`]).
    pub struct ProcessList: 4 {
        0x0 =>
            /// `List`: the first process, 0 for none.
            pub head: u32,
    }
}

/// Adopt the process list at `at` (`man+0x2b4/0x2b8/0x2bc`, in `WScriptMan_ctor`).
pub fn adopt_process_list(c: &mut Cpu, at: u32) -> &mut ProcessList {
    c.object::<ProcessList>(at)
}

/// The first process of the list at `list` (typed when live, else the guest word).
pub fn process_list_head(c: &mut Cpu, list: u32) -> u32 {
    c.read_object(list, |l: &ProcessList| l.head)
}

/// Set the first process of the list at `list` (typed when live, else the guest word).
pub fn set_process_list_head(c: &mut Cpu, list: u32, head: u32) {
    c.with_view(list, |l: &mut ProcessList| l.head = head);
}

ssx3_ee_rt::guest_struct! {
    /// `cCollectPool` (`man+0x2c0`): the instances a mission collects.
    pub struct CollectPool: 0x10c {
        0x0 =>
            /// `PoolId` (-1: unused).
            pub pool_id: u32,
        0x4 =>
            /// `Size`.
            pub size: i32,
        0x8 =>
            /// `NumInstIds`.
            pub num_inst_ids: i32,
        0xc =>
            /// `InstIds` (-1: none).
            pub inst_ids: [u32; 64],
    }
}

impl CollectPool {
    /// The ids the pool holds.
    pub const MAX_INST_IDS: usize = 64;
}

/// Adopt the collect pool at `at` (`man+0x2c0`, in `WScriptMan_ctor`).
pub fn adopt_collect_pool(c: &mut Cpu, at: u32) -> &mut CollectPool {
    c.object::<CollectPool>(at)
}

/// Read the collect pool at `at` (typed when live, else the guest words).
pub fn read_collect_pool<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&CollectPool) -> R) -> R {
    c.read_object(at, f)
}

/// Change the collect pool at `at` (typed when live, else the guest words).
pub fn with_collect_pool<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut CollectPool) -> R) -> R {
    c.with_view(at, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cWScriptProcess` (tag "WScriptProcess", 0x60; also the first 0x60 bytes of a mission).
    pub struct WScriptProcess: 0x60 {
        0x00 =>
            /// `State`.
            pub state: i32,
        0x04 =>
            /// `NumTasks`.
            pub num_tasks: i32,
        0x08 =>
            /// `RunningTask` (`num_tasks`: none running).
            pub running_task: i32,
        0x0c =>
            /// `StateSectionId` (`cWScriptProcessState::SectionId`).
            pub state_section_id: u32,
        0x10 =>
            /// `Manager`.
            pub manager: u32,
        0x14 =>
            /// `Tasks`: the first task of the "WScriptTasks" array ([`task_at`]).
            pub tasks: u32,
        0x18 =>
            /// `Next`: the next process of its [`ProcessList`].
            pub next: u32,
        0x1c =>
            /// `Local`: the process's Luno table (a pointer, by value).
            pub local: u32,
        0x20 =>
            /// `ProcessId`.
            pub process_id: u32,
        0x24 =>
            /// `SectionId`.
            pub section_id: u32,
        0x28 =>
            /// `ProcessScriptCode`: start, update, end.
            pub process_script_code: [u32; 3],
        0x34 =>
            /// `EventScriptCode`: one per event type.
            pub event_script_code: [u32; 10],
    }
    // The vptr stays a guest word: virtual calls read it.
    skip [(0x5c, 4)]
}

impl WScriptProcess {
    /// The vptr (a guest word).
    pub const VPTR: u32 = 0x5c;
}

ssx3_ee_rt::guest_struct! {
    /// `cWScriptMission`'s own members (tag "WScriptMission", 0x78), at the same address as its
    /// [`WScriptProcess`]: only `0x60..0x78` are this object's.
    pub struct WScriptMissionPart: 0x78 {
        0x60 =>
            /// `Scope` (2: local).
            pub scope: i32,
        0x64 =>
            /// `SortKey`.
            pub sort_key: i32,
        0x68 =>
            /// `MissionScriptCode`.
            pub mission_script_code: [u32; 4],
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cWScriptTask` (0x44, an element of a "WScriptTasks" array).
    pub struct WScriptTask: 0x44 {
        0x00 =>
            /// `State`.
            pub state: i32,
        0x04 =>
            /// `TaskId`.
            pub task_id: u32,
        0x08 =>
            /// `TaskScriptCode`: start, update, end.
            pub task_script_code: [u32; 3],
        0x14 =>
            /// `EventScriptCode`: one per event type.
            pub event_script_code: [u32; 10],
        0x3c =>
            /// `Process`: the owner.
            pub process: u32,
    }
    // The vptr stays a guest word: virtual calls read it.
    skip [(0x40, 4)]
}

impl WScriptTask {
    /// The vptr (a guest word).
    pub const VPTR: u32 = 0x40;
}

/// A task record's size (the array's stride).
pub const TASK_SIZE: u32 = 0x44;
/// The task array's count cookie before the first task (`new[]`'s header; a guest word).
pub const TASK_ARRAY_HEADER: u32 = 0x10;

/// The address of task `k` of the array whose first task is at `tasks` (32-bit, wrapping).
pub fn task_at(tasks: u32, k: u32) -> u32 {
    tasks.wrapping_add(k.wrapping_mul(TASK_SIZE))
}

/// Adopt the process at `at` (in `cWScriptProcess_ctor`).
pub fn adopt_process(c: &mut Cpu, at: u32) -> &mut WScriptProcess {
    c.object::<WScriptProcess>(at)
}

/// Read the process at `at` (typed when live, else the guest words).
pub fn read_process<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WScriptProcess) -> R) -> R {
    c.read_object(at, f)
}

/// Change the process at `at` (typed when live, else the guest words).
pub fn with_process<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WScriptProcess) -> R) -> R {
    c.with_view(at, f)
}

/// The process after the one at `p` in its list (`Next`).
pub fn process_next(c: &mut Cpu, p: u32) -> u32 {
    read_process(c, p, |p| p.next)
}

/// Link the process at `p` to `next` (`Next`).
pub fn set_process_next(c: &mut Cpu, p: u32, next: u32) {
    with_process(c, p, |p| p.next = next);
}

/// Adopt the mission members at `at` (in `cWScriptMission_ctor`, after the process constructor
/// adopted the [`WScriptProcess`] there).
pub fn adopt_mission_part(c: &mut Cpu, at: u32) -> &mut WScriptMissionPart {
    c.object::<WScriptMissionPart>(at)
}

/// Read the mission members at `at` (typed when live, else the guest words).
pub fn read_mission_part<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WScriptMissionPart) -> R) -> R {
    c.read_object(at, f)
}

/// Change the mission members at `at` (typed when live, else the guest words).
pub fn with_mission_part<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut WScriptMissionPart) -> R,
) -> R {
    c.with_view(at, f)
}

/// Adopt the task at `at` (in `cWScriptTask_ctor`).
pub fn adopt_task(c: &mut Cpu, at: u32) -> &mut WScriptTask {
    c.object::<WScriptTask>(at)
}

/// Read the task at `at` (typed when live, else the guest words).
pub fn read_task<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WScriptTask) -> R) -> R {
    c.read_object(at, f)
}

/// Change the task at `at` (typed when live, else the guest words).
pub fn with_task<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WScriptTask) -> R) -> R {
    c.with_view(at, f)
}

ssx3_ee_rt::guest_struct! {
    /// `cWScriptCacheEntry` (an element of the "tWScriptCache" array): one section's script.
    pub struct WScriptCacheEntry: 0xc {
        0x0 =>
            /// `mState` (`eWScriptCacheState`; the ctor stores 0).
            pub state: i16,
        0x2 =>
            /// `mStreamed`.
            pub streamed: i16,
        0x4 =>
            /// `mAsyncHandle` (the ctor stores -1).
            pub async_handle: i32,
        0x8 =>
            /// `mpScriptHeader`: the loaded script image (a guest pointer).
            pub script_header: u32,
    }
}

/// A cache entry's size (the array's stride).
pub const CACHE_ENTRY_SIZE: u32 = 0xc;
/// The entry array's count cookie before the first entry (`new[]`'s header; a guest word).
pub const CACHE_ARRAY_HEADER: u32 = 0x10;

/// The address of entry `k` of the array whose first entry is at `entries` (32-bit, wrapping).
pub fn cache_entry_at(entries: u32, k: u32) -> u32 {
    entries.wrapping_add(k.wrapping_mul(CACHE_ENTRY_SIZE))
}

/// Adopt the cache entry at `at` (in `tWScriptCache_ctor`).
pub fn adopt_cache_entry(c: &mut Cpu, at: u32) -> &mut WScriptCacheEntry {
    c.object::<WScriptCacheEntry>(at)
}

/// Read the cache entry at `at` (typed when live, else the guest words).
pub fn read_cache_entry<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WScriptCacheEntry) -> R) -> R {
    c.read_object(at, f)
}

/// Change the cache entry at `at` (typed when live, else the guest words).
pub fn with_cache_entry<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WScriptCacheEntry) -> R) -> R {
    c.with_view(at, f)
}

/// `cWScriptCache` fields (the guest layout, only the view and the fixtures use it).
pub const WSCRIPT_CACHE_WORLD: u32 = 0x00;
pub const WSCRIPT_CACHE_BASE: u32 = 0x04;
pub const WSCRIPT_CACHE_COUNT: u32 = 0x08;
pub const WSCRIPT_CACHE_CURRENT: u32 = 0x0c;

/// `cWScriptCache` (`world+4`, 0x10 bytes, tag "cWScriptCache") as typed state
/// (`docs/plans/typed-state.md`): the world, the section entries (a guest array of `0xc`-byte
/// entries behind a `0x10`-byte count header) and the section count, and the loading count the
/// game never sets. The block is the handle; its guest bytes are written by [`GuestObject::store`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WScriptCache {
    pub world: u32,
    pub entries: u32,
    pub count: u32,
    pub loading: u32,
}

impl GuestObject for WScriptCache {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let w = |bus: &mut Bus, o: u32| bus.read32(addr.wrapping_add(o));
        WScriptCache {
            world: w(bus, WSCRIPT_CACHE_WORLD),
            entries: w(bus, WSCRIPT_CACHE_BASE),
            count: w(bus, WSCRIPT_CACHE_COUNT),
            loading: w(bus, WSCRIPT_CACHE_CURRENT),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (o, v) in [
            (WSCRIPT_CACHE_WORLD, self.world),
            (WSCRIPT_CACHE_BASE, self.entries),
            (WSCRIPT_CACHE_COUNT, self.count),
            (WSCRIPT_CACHE_CURRENT, self.loading),
        ] {
            bus.write32(addr.wrapping_add(o), v);
        }
    }
}

impl WScriptCache {
    /// The address of section entry `index` (32-bit product, wrapping).
    pub fn entry_addr(&self, index: u32) -> u32 {
        cache_entry_at(self.entries, index)
    }
}

/// The cache at `addr`, to change (loaded from its block the first time).
pub fn cache(c: &mut Cpu, addr: u32) -> &mut WScriptCache {
    c.object::<WScriptCache>(addr)
}

/// The cache at `addr`, read (a block no typed code has written is read as it is).
pub fn read_cache(c: &mut Cpu, addr: u32) -> WScriptCache {
    c.read_object::<WScriptCache, _>(addr, |w| *w)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u32 = 0x0010_0000;
    const MAN: u32 = 0x0011_0000;

    /// `n` bytes of distinct nonzero words (`tag` in the top byte, the word index below).
    fn words(n: u32, tag: u32) -> Vec<u8> {
        (0..n.div_ceil(4))
            .flat_map(|i| ((tag << 24) | (i + 1)).to_le_bytes())
            .take(n as usize)
            .collect()
    }

    /// Load `T` from distinct words, clear the block, store: the bytes in `written` come back,
    /// every other byte (skips, a partial struct's unnamed bytes) is left as cleared.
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
        WScriptMan::check_layout();
        MissionMenuQueue::check_layout();
        ProcessList::check_layout();
        CollectPool::check_layout();
        WScriptProcess::check_layout();
        WScriptMissionPart::check_layout();
        WScriptTask::check_layout();
        WScriptCacheEntry::check_layout();
        assert_eq!(WScriptMan::SIZE, 0x498);
        assert_eq!(MissionMenuQueue::SIZE, 0xc8);
        assert_eq!(CollectPool::SIZE, 0x10c);
        assert_eq!(WScriptProcess::SIZE, 0x60);
        assert_eq!(WScriptMissionPart::SIZE, 0x78);
        assert_eq!(WScriptTask::SIZE, TASK_SIZE);
        assert_eq!(WScriptCacheEntry::SIZE, CACHE_ENTRY_SIZE);
        // The event list ends at the menu queue, the queue at `World`, the pool at the tables,
        // the tables at the vptr.
        assert_eq!(
            WScriptMan::EVENT_LIST as usize + WScriptMan::EVENT_LIST_BYTES,
            WScriptMan::MENU_QUEUE as usize
        );
        assert_eq!(WScriptMan::MENU_QUEUE + MissionMenuQueue::SIZE, 0x28c);
        assert_eq!(WScriptMan::COLLECT_POOL + CollectPool::SIZE, 0x3cc);
        assert_eq!(
            0x3cc + 4 * WScriptMan::GLOBAL_TABLES as u32,
            WScriptMan::VPTR
        );
        assert_eq!(
            MissionMenuQueue::QUEUE as usize + 0xc * MissionMenuQueue::ENTRIES,
            0xc8
        );
        // A mission's members follow the process, the task's vptr ends the record.
        assert_eq!(WScriptProcess::VPTR + 4, 0x60);
        assert_eq!(WScriptTask::VPTR + 4, TASK_SIZE);
    }

    #[test]
    fn views_round_trip_their_blocks() {
        round_trip::<WScriptMan>(0x498, &[(0, 0x1c4), (0x28c, 0x28), (0x3cc, 0xc8)]);
        round_trip::<MissionMenuQueue>(0xc8, &[(0, 0xc8)]);
        round_trip::<ProcessList>(4, &[(0, 4)]);
        round_trip::<CollectPool>(0x10c, &[(0, 0x10c)]);
        round_trip::<WScriptProcess>(0x60, &[(0, 0x5c)]);
        round_trip::<WScriptMissionPart>(0x78, &[(0x60, 0x18)]);
        round_trip::<WScriptTask>(0x44, &[(0, 0x40)]);
        round_trip::<WScriptCacheEntry>(0xc, &[(0, 0xc)]);
    }

    #[test]
    fn fields_read_their_words_at_the_old_offsets() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(AT, &words(0x498, 0x11));
        let w = |c: &mut Cpu, off: u32| c.bus.read32(AT + off);
        let want = [0x0, 0x20, 0x38, 0x3c, 0x40, 0x44, 0x48, 0x4c, 0x1c0];
        let want: Vec<u32> = want.iter().map(|&o| w(&mut c, o)).collect();
        let more = [0x28c, 0x290, 0x2a0, 0x2a4, 0x2b0, 0x3cc, 0x490];
        let more: Vec<u32> = more.iter().map(|&o| w(&mut c, o)).collect();
        let list = c
            .bus
            .read_bytes(AT + WScriptMan::EVENT_LIST, WScriptMan::EVENT_LIST_BYTES);
        read_wscript_man(&mut c, AT, |m| {
            assert_eq!(m.being as u32, want[0]);
            assert_eq!(m.mission_ticks as u32, want[1]);
            assert_eq!(m.mission_trick, [want[2], want[3]]);
            assert_eq!(m.num_events as u32, want[4]);
            let e = m.events[0];
            assert_eq!((e.event_id, e.inst_id, e.arg), (want[5], want[6], want[7]));
            assert_eq!(m.events[31].arg, want[8]);
            assert_eq!(m.world, more[0]);
            assert_eq!(m.inst, more[1]);
            assert_eq!(m.local_mission_id, more[2]);
            assert_eq!(m.current_process, more[3]);
            assert_eq!(m.local_mission_cmd_id, more[4]);
            assert_eq!(m.global_tables[0], more[5]);
            assert_eq!(m.global_tables[49], more[6]);
            assert_eq!(m.event_list_bytes().to_vec(), list);
        });

        let q = AT + WScriptMan::MENU_QUEUE;
        let mq = WScriptMan::MENU_QUEUE;
        let (cur, entry_cmd, last_being) =
            (w(&mut c, mq), w(&mut c, mq + 0xc), w(&mut c, mq + 0xc4));
        read_menu_queue(&mut c, q, |m| {
            assert_eq!(m.current as u32, cur);
            assert_eq!(m.queue[0].cmd as u32, entry_cmd);
            assert_eq!(m.queue[15].being as u32, last_being);
        });
        let p = AT + WScriptMan::COLLECT_POOL;
        let po = WScriptMan::COLLECT_POOL;
        let (id, last) = (w(&mut c, po), w(&mut c, po + 0x108));
        read_collect_pool(&mut c, p, |m| {
            assert_eq!(m.pool_id, id);
            assert_eq!(m.inst_ids[63], last);
        });
        let head = w(&mut c, WScriptMan::ACTIVE_LIST);
        assert_eq!(
            process_list_head(&mut c, AT + WScriptMan::ACTIVE_LIST),
            head
        );

        let (next, sid, code, ev) = (
            w(&mut c, 0x18),
            w(&mut c, 0x24),
            w(&mut c, 0x30),
            w(&mut c, 0x58),
        );
        read_process(&mut c, AT, |p| {
            assert_eq!(p.next, next);
            assert_eq!(p.section_id, sid);
            assert_eq!(p.process_script_code[2], code);
            assert_eq!(p.event_script_code[9], ev);
        });
        assert_eq!(process_next(&mut c, AT), next);
        let (scope, mcode) = (w(&mut c, 0x60), w(&mut c, 0x74));
        read_mission_part(&mut c, AT, |m| {
            assert_eq!(m.scope as u32, scope);
            assert_eq!(m.mission_script_code[3], mcode);
        });
        let (tid, tev, tproc) = (w(&mut c, 0x4), w(&mut c, 0x38), w(&mut c, 0x3c));
        read_task(&mut c, AT, |t| {
            assert_eq!(t.task_id, tid);
            assert_eq!(t.event_script_code[9], tev);
            assert_eq!(t.process, tproc);
        });
        let (state, streamed) = (c.bus.read16(AT), c.bus.read16(AT + 2));
        let (handle, header) = (w(&mut c, 4), w(&mut c, 8));
        read_cache_entry(&mut c, AT, |e| {
            assert_eq!(e.state as u16, state);
            assert_eq!(e.streamed as u16, streamed);
            assert_eq!(e.async_handle as u32, handle);
            assert_eq!(e.script_header, header);
        });
    }

    /// The manager and its five embedded objects: each flushes only its own bytes, the vptr is
    /// raw code's, and the free writes everything back.
    #[test]
    fn the_manager_and_its_parts_share_one_block() {
        let mut c = Cpu::detached();
        let bytes = words(0x498, 0x22);
        c.note_block(MAN, 0x498);
        c.bus.write_bytes(MAN, &bytes);
        let mut expect = bytes;
        let mut put = |off: u32, v: u32| {
            expect[off as usize..][..4].copy_from_slice(&v.to_le_bytes());
        };
        adopt_wscript_man_with_parts(&mut c, MAN).world = 0x0050_0000;
        put(0x28c, 0x0050_0000);
        with_menu_queue(&mut c, MAN + WScriptMan::MENU_QUEUE, |q| {
            q.next = 3;
            q.queue[2].cmd = -1;
        });
        put(0x1c4 + 4, 3);
        put(0x1c4 + 8 + 2 * 0xc + 4, u32::MAX);
        with_wscript_man(&mut c, MAN, |m| {
            m.num_events = 1;
            m.events[0].event_id = 0x0007_0003;
            m.global_tables[49] = 0x0060_0000;
        });
        put(0x40, 1);
        put(0x44, 0x0007_0003);
        put(0x490, 0x0060_0000);
        for (k, list) in [
            WScriptMan::IDLE_LIST,
            WScriptMan::ACTIVE_LIST,
            WScriptMan::ADD_LIST,
        ]
        .into_iter()
        .enumerate()
        {
            set_process_list_head(&mut c, MAN + list, 0x0070_0000 + k as u32);
            put(list, 0x0070_0000 + k as u32);
        }
        with_collect_pool(&mut c, MAN + WScriptMan::COLLECT_POOL, |p| {
            p.num_inst_ids = 2;
            p.inst_ids[63] = 9;
        });
        put(0x2c0 + 8, 2);
        put(0x2c0 + 0x108, 9);
        assert_eq!(
            process_list_head(&mut c, MAN + WScriptMan::ACTIVE_LIST),
            0x0070_0001
        );
        // The virtual delete's raw code writes the vptr meanwhile.
        c.bus.write32(MAN + WScriptMan::VPTR, 0x0047_0000);
        put(0x494, 0x0047_0000);
        // Flush the manager first, then the parts; then free (writes everything again).
        c.sync_object(MAN);
        c.free_block(MAN);
        assert_eq!(c.bus.read_bytes(MAN, 0x498), expect);
    }

    /// A mission: the process and the mission members at one address, flushed in either order.
    #[test]
    fn a_mission_part_and_its_process_share_one_block() {
        let bytes = words(0x78, 0x33);
        let mut expect = bytes.clone();
        expect[0x18..0x1c].copy_from_slice(&0x0080_0000u32.to_le_bytes());
        expect[0x64..0x68].copy_from_slice(&7i32.to_le_bytes());
        expect[0x5c..0x60].copy_from_slice(&0x0047_1000u32.to_le_bytes());
        for process_first in [true, false] {
            let mut c = Cpu::detached();
            c.bus.write_bytes(AT, &bytes);
            let mut p = WScriptProcess::load(&mut c.bus, AT);
            let mut m = WScriptMissionPart::load(&mut c.bus, AT);
            p.next = 0x0080_0000;
            m.sort_key = 7;
            c.bus.write32(AT + WScriptProcess::VPTR, 0x0047_1000);
            if process_first {
                p.store(&mut c.bus, AT);
                m.store(&mut c.bus, AT);
            } else {
                m.store(&mut c.bus, AT);
                p.store(&mut c.bus, AT);
            }
            assert_eq!(
                c.bus.read_bytes(AT, 0x78),
                expect,
                "process first: {process_first}"
            );
        }
        // Both live in the machine's tables: the free writes both back.
        let mut c = Cpu::detached();
        c.note_block(AT, 0x78);
        c.bus.write_bytes(AT, &bytes);
        adopt_process(&mut c, AT);
        adopt_mission_part(&mut c, AT).sort_key = 7;
        set_process_next(&mut c, AT, 0x0080_0000);
        c.bus.write32(AT + WScriptProcess::VPTR, 0x0047_1000);
        assert_eq!(read_mission_part(&mut c, AT, |m| m.sort_key), 7);
        assert_eq!(process_next(&mut c, AT), 0x0080_0000);
        c.free_block(AT);
        assert_eq!(c.bus.read_bytes(AT, 0x78), expect);
    }

    #[test]
    fn tasks_and_cache_entries_live_per_element() {
        let mut c = Cpu::detached();
        let block = AT;
        let tasks = block + TASK_ARRAY_HEADER;
        c.note_block(block, TASK_ARRAY_HEADER + 3 * TASK_SIZE);
        c.bus
            .write_bytes(block, &words(TASK_ARRAY_HEADER + 3 * TASK_SIZE, 0x44));
        let mut expect = c
            .bus
            .read_bytes(block, (TASK_ARRAY_HEADER + 3 * TASK_SIZE) as usize);
        for k in 0..3 {
            adopt_task(&mut c, task_at(tasks, k)).task_id = 100 + k;
            let off = (TASK_ARRAY_HEADER + k * TASK_SIZE + 4) as usize;
            expect[off..off + 4].copy_from_slice(&(100 + k).to_le_bytes());
        }
        with_task(&mut c, task_at(tasks, 2), |t| t.state = -1);
        let off = (TASK_ARRAY_HEADER + 2 * TASK_SIZE) as usize;
        expect[off..off + 4].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(read_task(&mut c, task_at(tasks, 1), |t| t.task_id), 101);
        c.free_block(block);
        assert_eq!(
            c.bus
                .read_bytes(block, (TASK_ARRAY_HEADER + 3 * TASK_SIZE) as usize),
            expect
        );
        assert_eq!(task_at(0x100, u32::MAX), 0x100u32.wrapping_sub(TASK_SIZE));

        let entries = MAN + CACHE_ARRAY_HEADER;
        c.note_block(MAN, CACHE_ARRAY_HEADER + 2 * CACHE_ENTRY_SIZE);
        c.bus
            .write_bytes(MAN, &words(CACHE_ARRAY_HEADER + 2 * CACHE_ENTRY_SIZE, 0x55));
        let e1 = cache_entry_at(entries, 1);
        let e = adopt_cache_entry(&mut c, e1);
        e.state = 0;
        e.async_handle = -1;
        with_cache_entry(&mut c, e1, |e| e.script_header = 0x0090_0000);
        assert_eq!(read_cache_entry(&mut c, e1, |e| e.async_handle), -1);
        c.free_block(MAN);
        assert_eq!(c.bus.read16(e1), 0);
        assert_eq!(c.bus.read32(e1 + 4), u32::MAX);
        assert_eq!(c.bus.read32(e1 + 8), 0x0090_0000);
        // The cookie and the other entry are untouched.
        let raw = words(CACHE_ARRAY_HEADER + 2 * CACHE_ENTRY_SIZE, 0x55);
        assert_eq!(c.bus.read_bytes(MAN, 0x1c), raw[..0x1c].to_vec());
        // Without a live object a view writes through at once.
        with_cache_entry(&mut c, e1, |e| e.streamed = 1);
        assert_eq!(c.bus.read16(e1 + 2), 1);
    }

    #[test]
    fn the_gp_word_holds_the_manager() {
        let mut c = Cpu::detached();
        c.g[GP][0] = 0x0050_0000;
        assert_eq!(the_wscript_man(&mut c), 0);
        c.bus.write32(0x0050_0000 + GP_WSCRIPT_MAN, MAN);
        assert_eq!(the_wscript_man(&mut c), MAN);
        c.bus.write32(MAN, 5);
        c.bus.write32(MAN + 0x290, 0x0061_0000);
        assert_eq!(wscript_being(&mut c), 5);
        assert_eq!(wscript_inst(&mut c), 0x0061_0000);
        c.note_block(MAN, 0x498);
        adopt_wscript_man(&mut c, MAN).inst = 0x0062_0000;
        assert_eq!(wscript_inst(&mut c), 0x0062_0000);
    }

    #[test]
    fn wscript_cache_view_round_trips() {
        let mut c = Cpu::detached();
        let addr = 0x20_0000;
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0x1111_0001 * (k + 1));
        }
        let w = WScriptCache::load(&mut c.bus, addr);
        assert_eq!(
            w,
            WScriptCache {
                world: 0x1111_0001,
                entries: 0x2222_0002,
                count: 0x3333_0003,
                loading: 0x4444_0004
            }
        );
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0);
        }
        w.store(&mut c.bus, addr);
        for k in 0..4u32 {
            assert_eq!(c.bus.read32(addr + 4 * k), 0x1111_0001 * (k + 1));
        }
        assert_eq!(w.entry_addr(3), 0x2222_0002 + 36);
        assert_eq!(w.entry_addr(u32::MAX), 0x2222_0002u32.wrapping_sub(12));
    }
}

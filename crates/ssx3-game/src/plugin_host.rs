//! Plugins in the game (`ssx3-plugin`, `docs/plans/plugins.md`): the override
//! slots their hooks go in, and the peaks and events they add.

use std::sync::OnceLock;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_plugin::Slots;
use ssx3_plugin::catalog::Catalog;

/// The generated code's override slots, for plugin hooks: every ported
/// function, and the addresses of `hookable.txt`.
pub struct GameSlots;

impl Slots for GameSlots {
    fn get(&self, addr: u32) -> Option<GuestFn> {
        ssx3_game_base::ports::get(addr)
    }

    fn set(&mut self, addr: u32, f: GuestFn) -> bool {
        ssx3_game_base::ports::set(addr, f)
    }
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

/// The peaks and events the loaded plugins add. Set once, at boot, by the
/// engine; the first call wins.
pub fn set_catalog(c: Catalog) {
    let _ = CATALOG.set(c);
}

static OVERLAYS: OnceLock<Vec<std::path::PathBuf>> = OnceLock::new();

/// The overlay folders of the loaded plugins (`<content>/overlay`), in load
/// order. Set once, at boot, by the engine; the first call wins.
pub fn set_overlays(v: Vec<std::path::PathBuf>) {
    let _ = OVERLAYS.set(v);
}

/// The overlay folders of the loaded plugins; a plugin finds its derived
/// content (the importer's files) next to its own overlay folder.
pub fn overlays() -> &'static [std::path::PathBuf] {
    OVERLAYS.get().map(Vec::as_slice).unwrap_or(&[])
}

/// What a plugin hears about its events: [`add_event_listener`].
#[derive(Clone, Copy)]
pub struct EventListener {
    /// A plugin event was picked (Select Peak screen): its world and course
    /// name are set, the load comes next. `back` is the return address for
    /// guest calls, as in the game's own hooks.
    pub started: fn(&mut ssx3_ee_rt::Cpu, &ssx3_plugin::catalog::Event, u32) -> crate::call::Flow,
    /// The plugin event is over (the front end is back, or another event
    /// starts): the next world and names are the game's own.
    pub ended: fn(&mut ssx3_ee_rt::Cpu),
}

static LISTENERS: std::sync::Mutex<Vec<EventListener>> = std::sync::Mutex::new(Vec::new());

/// Be told when an event of the catalog is started from the menu and when it
/// ends (`SSX3_EVENT=<plugin>/<event>` boots do not call `started`: the
/// plugin knows its event from the variable). A plugin calls this from
/// `Plugin::install`.
pub fn add_event_listener(l: EventListener) {
    LISTENERS.lock().unwrap().push(l);
}

pub(crate) fn event_started(c: &mut ssx3_ee_rt::Cpu, event: &str, back: u32) -> crate::call::Flow {
    let Some(e) = catalog().event(event) else {
        return Ok(());
    };
    notify_started(c, e, back)
}

fn notify_started(
    c: &mut ssx3_ee_rt::Cpu,
    e: &ssx3_plugin::catalog::Event,
    back: u32,
) -> crate::call::Flow {
    let all: Vec<EventListener> = LISTENERS.lock().unwrap().clone();
    for l in all {
        (l.started)(c, e, back)?;
    }
    Ok(())
}

pub(crate) fn event_ended(c: &mut ssx3_ee_rt::Cpu) {
    let all: Vec<EventListener> = LISTENERS.lock().unwrap().clone();
    for l in all {
        (l.ended)(c);
    }
}

/// The plugins' catalog (empty without plugins).
pub fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(Catalog::default)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, S1, V0};
    use ssx3_plugin::hooks::{HookError, Hooks, Owners, Prev};

    use super::*;
    use crate::difftest::fresh;

    /// `CameraBoundObj_GetRotX` (0x176448): returns `this + 0xc`.
    const GET_ROT_X: u32 = 0x0017_6448;

    static PREV: Prev = Prev::new();
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// The hook changes the result only on the thread of the test that set
        /// this: it stays in the process-wide slot, invisible to other tests.
        static ACTIVE: Cell<bool> = const { Cell::new(false) };
    }

    fn add_four(c: &mut Cpu) {
        PREV.call(c);
        if ACTIVE.get() {
            CALLS.fetch_add(1, Ordering::Relaxed);
            c.g[V0][0] = c.g[V0][0].wrapping_add(4);
        }
    }

    /// Run the function at `addr` the way a guest call does: through its slot.
    fn call(addr: u32, this: u32) -> u64 {
        let mut c = fresh();
        c.g[A0][0] = this as u64;
        let f = ssx3_ee_rt::funcs::lookup(addr).expect("function table");
        f(&mut c);
        c.g[V0][0]
    }

    #[test]
    fn a_plugin_hook_wraps_a_ported_function_through_its_real_slot() {
        let mut slots = GameSlots;
        let mut owners = Owners::default();
        assert_eq!(call(GET_ROT_X, 0x1000), 0x100c);
        Hooks::new(&mut slots, &mut owners, "test")
            .chain(GET_ROT_X, add_four, &PREV)
            .unwrap();
        ACTIVE.set(true);
        assert_eq!(
            call(GET_ROT_X, 0x1000),
            0x1010,
            "the hook ran after the port"
        );
        assert_eq!(CALLS.load(Ordering::Relaxed), 1);
        ACTIVE.set(false);
        assert_eq!(
            call(GET_ROT_X, 0x1000),
            0x100c,
            "transparent when not active"
        );
    }

    thread_local! {
        static HEARD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn heard_started(
        _c: &mut Cpu,
        e: &ssx3_plugin::catalog::Event,
        back: u32,
    ) -> crate::call::Flow {
        HEARD.with(|h| h.borrow_mut().push(format!("start {} {back:#x}", e.id)));
        Ok(())
    }

    fn heard_ended(_c: &mut Cpu) {
        HEARD.with(|h| h.borrow_mut().push("end".into()));
    }

    #[test]
    fn event_listeners_hear_the_start_and_the_end() {
        add_event_listener(EventListener {
            started: heard_started,
            ended: heard_ended,
        });
        let event = ssx3_plugin::catalog::Event {
            id: "p/e".into(),
            plugin: "p".into(),
            name: Some("E".into()),
            name_key: None,
            peak: "p/k".into(),
            kind: ssx3_plugin::manifest::Kind::Race,
            template: "ARA1".into(),
            world: "W".into(),
            career: false,
        };
        let mut c = fresh();
        notify_started(&mut c, &event, 0x1234).unwrap();
        event_ended(&mut c);
        HEARD.with(|h| assert_eq!(*h.borrow(), ["start p/e 0x1234", "end"]));
    }

    /// `cWorldCache_StreamerAttachSdb(streamer, file, cache)`, `cWorldCache_StreamerReset(streamer)`.
    const ATTACH: u32 = 0x003a_9000;
    const RESET: u32 = 0x003a_9188;

    static PREV_ATTACH: Prev = Prev::new();
    static PREV_RESET: Prev = Prev::new();

    const MODULE: u32 = 0x0100_0000;

    thread_local! {
        static SEEN: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The way a course plugin takes to the section file, from guest memory alone: the game module's
    /// world, its cache, the file. It is built outside this repository: these offsets are its
    /// interface (`docs/plugins.md`), so do not replace the reads with typed ones. That the loads and
    /// the constructors write the words is for their own tests.
    fn look(c: &mut Cpu) {
        if ACTIVE.get() {
            let world = c.bus.read32(MODULE + 0x10);
            let cache = c.bus.read32(world);
            let file = c.bus.read32(cache + 0x14);
            SEEN.with(|s| s.borrow_mut().push(file));
        }
    }

    fn after_attach(c: &mut Cpu) {
        PREV_ATTACH.call(c);
        look(c);
    }

    fn after_reset(c: &mut Cpu) {
        PREV_RESET.call(c);
        look(c);
    }

    #[test]
    fn a_plugin_finds_the_section_file_in_guest_memory() {
        const WORLD: u32 = 0x0100_1000;
        const CACHE: u32 = 0x0100_2000;
        const STREAMER: u32 = CACHE + 0x10;
        const FILE: u32 = 0x0100_8000;

        let mut owners = Owners::default();
        let mut slots = GameSlots;
        let mut hooks = Hooks::new(&mut slots, &mut owners, "course");
        hooks.chain(ATTACH, after_attach, &PREV_ATTACH).unwrap();
        hooks.chain(RESET, after_reset, &PREV_RESET).unwrap();

        let mut c = fresh();
        let call = |c: &mut Cpu, addr: u32, args: [u32; 3]| {
            for (i, a) in args.into_iter().enumerate() {
                c.g[A0 + i][0] = u64::from(a);
            }
            ssx3_ee_rt::funcs::lookup(addr).expect("function table")(c);
        };
        // The live objects, as the load makes them: no frame in between.
        ssx3_game_base::race::GameModule::set_world(&mut c, MODULE, WORLD);
        c.object::<ssx3_game_base::world::World>(WORLD).cache = CACHE;
        c.sync_object(WORLD);
        // The streamer is live, and memory does not hold what it does.
        call(&mut c, RESET, [STREAMER, 0, 0]);
        ACTIVE.set(true);
        call(&mut c, ATTACH, [STREAMER, FILE, CACHE]);
        call(&mut c, RESET, [STREAMER, 0, 0]);
        ACTIVE.set(false);
        SEEN.with(|s| assert_eq!(*s.borrow(), [FILE, 0]));
    }

    /// `SectionAllocator_Alloc(allocator, size, flags)`, `WorldBlockPool_AllocBlock(pool)`.
    const SECTION_ALLOC: u32 = 0x003a_7878;
    const ALLOC_BLOCK: u32 = 0x003a_7768;

    static PREV_ALLOC_BLOCK: Prev = Prev::new();

    /// The way a course plugin makes room for a resource bigger than the pool's blocks: the return
    /// address says that the section allocator asks, and `s1` holds the size it wants.
    fn bigger_block(c: &mut Cpu) {
        if ACTIVE.get() && matches!(c.g[RA][0] as u32, 0x003a_78a8 | 0x003a_79d0) {
            let block = c.bus.read32(c.g[A0][0] as u32 + 0x10);
            let size = c.g[S1][0] as u32 + 16;
            SEEN.with(|s| s.borrow_mut().extend([c.g[RA][0] as u32, size]));
            c.bus.write32(block + 4, size);
        }
        PREV_ALLOC_BLOCK.call(c);
    }

    #[test]
    fn a_plugin_makes_a_block_for_a_big_resource() {
        const POOL: u32 = 0x0100_0000;
        const BLOCKS: u32 = 0x0100_1000;
        const ALLOCATOR: u32 = 0x0100_2000;
        const DATA: [u32; 2] = [0x0110_0000, 0x0120_0000];

        let mut owners = Owners::default();
        let mut slots = GameSlots;
        let mut hooks = Hooks::new(&mut slots, &mut owners, "course");
        hooks
            .chain(ALLOC_BLOCK, bigger_block, &PREV_ALLOC_BLOCK)
            .unwrap();

        // A pool of two free blocks of 0x2_0000 bytes, and an allocator without a block.
        let mut c = fresh();
        for (i, data) in DATA.into_iter().enumerate() {
            let block = BLOCKS + 0x18 * i as u32;
            c.bus.write32(block, data);
            c.bus.write32(block + 4, 0x2_0000);
            c.bus
                .write32(block + 0x14, if i == 0 { block + 0x18 } else { 0 });
        }
        c.bus.write32(POOL + 0x10, BLOCKS);
        c.bus.write32(ALLOCATOR, POOL);

        ACTIVE.set(true);
        for (size, data) in [(0x3_0000, DATA[0]), (0x4_0000, DATA[1])] {
            for (reg, value) in [(A0, ALLOCATOR), (A1, size), (A2, 0)] {
                c.g[reg][0] = u64::from(value);
            }
            c.pc = SECTION_ALLOC;
            ssx3_ee_rt::funcs::lookup(SECTION_ALLOC).expect("function table")(&mut c);
            assert_eq!(c.g[V0][0] as u32, data);
        }
        ACTIVE.set(false);
        // The first block of an allocator, then one more for a request that fits in none.
        let asked = [0x003a_78a8, 0x3_0010, 0x003a_79d0, 0x4_0010];
        SEEN.with(|s| assert_eq!(*s.borrow(), asked));
    }

    #[test]
    fn every_function_has_a_slot() {
        // Every function has a slot (ported or not); 0x3fd810, the game's
        // import table, is data and has none.
        let mut slots = GameSlots;
        assert!(slots.get(0x0028_2a80).is_some());
        assert!(slots.get(0x003f_d810).is_none());
        static P: Prev = Prev::new();
        let mut owners = Owners::default();
        let mut h = Hooks::new(&mut slots, &mut owners, "test");
        assert_eq!(
            h.chain(0x003f_d810, add_four, &P),
            Err(HookError::NoSlot(0x003f_d810))
        );
        // A hook wraps what the slot holds, the function's port.
        assert!(ssx3_game_base::ports::get(0x0028_2a80).is_some());
    }
}

//! The login's save on a whole memory card: its create, load, update and delete run against a card
//! in memory, once with the original functions and once with the typed ones.
//!
//! Both make the same driver calls with the same bytes, in the same order. So the power can go, or
//! the card can fail, at any call: the card holds the same afterwards.

use crate::difftest::fakes::{FAKE, fall_back, hook, prev_cell};
use crate::difftest::{self, DATA, GAME_GP};
use crate::ssx3_ee;
use crate::{slogin, slogin_2, slogin_3, slogin_6, slogin_7, slogin_8};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::call_indirect;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const LOGIN_INIT: u32 = 0x003f_7ee0;
const LOGIN_CREATE: u32 = 0x003f_7f48;
const LOGIN_LOAD: u32 = 0x003f_8000;
const LOGIN_UPDATE: u32 = 0x003f_8048;
const LOGIN_DELETE: u32 = 0x003f_80c0;
const LOGIN_POLL: u32 = 0x003f_80e0;
/// The game's icon for the save.
const ICON: u32 = 0x0044_2a60;

const BASE: u32 = DATA + 0x6e_0000;
const SETTINGS: u32 = BASE;
const DRIVER: u32 = BASE + 0x100;
const STATE: u32 = BASE + 0x200;
const NEW: u32 = BASE + 0x300;
const LOADED: u32 = BASE + 0x400;
const HEAP: u32 = BASE + 0x1000;
const HEAP_SIZE: u32 = 0x2_0000;

/// The driver's functions: this and their offset in its table.
const DRIVER_CALL: u32 = 0x0100_0000 + FAKE + 0x800;
const FUNCTIONS: u32 = 17;
const RETURN: u32 = 0x0dea_d000;
const POWER_CUT: u32 = 0xdead_0000;

const ACCOUNTS: [&[u8; 34]; 2] = [
    b"first.rider\0\0\0\0\0\0hunter2\0\0\0\0\0\0\0\0\0\0",
    b"sixteen.letters.\0another-password\0",
];

/// Errors of the driver: no card, not found, full, an error that a step does not know.
const ERRORS: [u32; 4] = [3, 4, 0xe, 0x33];
const NOT_FOUND: u32 = 4;
const END_OF_FILE: u32 = 0xa;
const NOT_EMPTY: u32 = 6;
/// The driver's functions that transfer bytes.
const READ: u32 = 0x28;
const WRITE: u32 = 0x2c;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// The machine stops at this driver call.
    PowerCut(usize),
    /// The card answers this driver call with an error and does nothing.
    Error(usize, u32),
}

/// A driver call: the function's offset, its numbers and its bytes.
type Call = (u32, Vec<u32>, Vec<Vec<u8>>);
type Files = BTreeMap<Vec<u8>, BTreeMap<Vec<u8>, Vec<u8>>>;

/// What a driver call answers once the card is done.
enum Work {
    /// The error and the detail.
    Done(u32, u32),
    /// A read or a write of the open file: the function, the caller's buffer and its size. The
    /// buffer stays the driver's until the card is done.
    Transfer(u32, u32, u32),
}

struct Card {
    files: Files,
    /// The directory that the last search found.
    found: Option<Vec<u8>>,
    /// The open file and the position in it.
    open: Option<(Vec<u8>, Vec<u8>, usize)>,
    /// The last call's work, and whether the card was asked for it.
    pending: Option<(Work, bool)>,
    calls: Vec<Call>,
    fault: Fault,
}

thread_local! {
    static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
    /// Whether the typed functions run.
    static TYPED: Cell<bool> = const { Cell::new(false) };
    static HEAP_USED: Cell<u32> = const { Cell::new(0) };
}

fn running() -> bool {
    CARD.with(|card| card.borrow().is_some())
}

fn typed(c: &mut Cpu, target: u32) {
    let tables = [
        slogin::TYPED,
        slogin_2::TYPED,
        slogin_3::TYPED,
        slogin_6::TYPED,
        slogin_7::TYPED,
        slogin_8::TYPED,
    ];
    let mut rows = tables.into_iter().flatten();
    let row = rows.find(|(at, ..)| *at == target);
    row.expect("the function is installed").1(c);
}

macro_rules! switched {
    ($($name:ident $shard:ident $generated:ident $slot:ident $target:literal;)*) => {
        $(fn $name(c: &mut Cpu) {
            if running() && TYPED.get() {
                return typed(c, $target);
            }
            fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
        })*
        fn arm() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                use std::ptr::addr_of_mut;
                $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                hook(addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266728), alloc, prev_cell(alloc));
                hook(addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266760), free, prev_cell(free));
            });
        }
    };
}

switched! {
    op_update s14 f_003f6ee0__generated OVERRIDE_003F6EE0 0x003f_6ee0;
    step_update s14 f_003f6f68__generated OVERRIDE_003F6F68 0x003f_6f68;
    step_poll s14 f_003f7708__generated OVERRIDE_003F7708 0x003f_7708;
    verify_icon s14 f_003f7de0__generated OVERRIDE_003F7DE0 0x003f_7de0;
    setup_icon_sys s14 f_003f8258__generated OVERRIDE_003F8258 0x003f_8258;
    open_step s14 f_003f8c38__generated OVERRIDE_003F8C38 0x003f_8c38;
    create_step s14 f_003fa8f8__generated OVERRIDE_003FA8F8 0x003f_a8f8;
    delete_step s14 f_003fae50__generated OVERRIDE_003FAE50 0x003f_ae50;
    hash_directory s15 f_003fbbe0__generated OVERRIDE_003FBBE0 0x003f_bbe0;
    verify_record s15 f_003fbfe0__generated OVERRIDE_003FBFE0 0x003f_bfe0;
    store_write s15 f_003fc548__generated OVERRIDE_003FC548 0x003f_c548;
    store_poll s15 f_003fca40__generated OVERRIDE_003FCA40 0x003f_ca40;
    alloc_block s15 f_003fce10__generated OVERRIDE_003FCE10 0x003f_ce10;
}

fn alloc(c: &mut Cpu) {
    if !running() {
        return fall_back(c, prev_cell(alloc), ssx3_ee::s07::f_00266728__generated);
    }
    let size = (c.g[A1][0] as u32).next_multiple_of(16);
    let at = HEAP + HEAP_USED.get();
    HEAP_USED.set(HEAP_USED.get() + size);
    assert!(HEAP_USED.get() <= HEAP_SIZE);
    c.g[V0][0] = sx(at);
    c.pc = c.g[RA][0] as u32;
}

/// Freed memory changes at once, so a transfer from a freed buffer shows.
fn free(c: &mut Cpu) {
    if !running() {
        return fall_back(c, prev_cell(free), ssx3_ee::s07::f_00266760__generated);
    }
    let [at, size] = [A1, A2].map(|r| c.g[r][0] as u32);
    if at != 0 {
        put(c, at, &vec![0xdd; size as usize]);
    }
    c.pc = c.g[RA][0] as u32;
}

fn text(c: &mut Cpu, at: u32) -> Vec<u8> {
    let bytes = (at..at + 0x40).map(|at| c.bus.read8(at));
    bytes.take_while(|&byte| byte != 0).collect()
}

fn bytes(c: &mut Cpu, at: u32, size: u32) -> Vec<u8> {
    (at..at + size).map(|at| c.bus.read8(at)).collect()
}

fn put(c: &mut Cpu, at: u32, bytes: &[u8]) {
    for (at, &byte) in (at..).zip(bytes) {
        c.bus.write8(at, byte);
    }
}

fn driver(c: &mut Cpu, target: u32) {
    let function = target.wrapping_sub(DRIVER_CALL);
    assert!(function < 4 * FUNCTIONS, "a call to {target:#x}");
    let a = [A0, A1, A2, A3].map(|r| c.g[r][0] as u32);
    let mut card = CARD.take().expect("a card");
    c.pc = c.g[RA][0] as u32;
    c.g[V0][0] = if function == 0x3c {
        sync(c, &mut card, a)
    } else {
        // Whether the caller cleared an unused argument register is not part of the call.
        let lanes = [2, 1, 1, 1, 1, 4, 1, 3, 3, 2, 3, 3, 3, 1, 0, 0, 1][function as usize / 4];
        let texts: &[usize] = match function {
            0 | 0x1c | 0x24 | 0x40 => &[0],
            0x14 | 0x20 => &[0, 1],
            _ => &[],
        };
        let numbers = (0..lanes).filter(|i| !texts.contains(i) && !(*i == 1 && function == WRITE));
        let mut lent: Vec<_> = texts.iter().map(|&i| text(c, a[i])).collect();
        // A write's bytes at the request. The card takes them later, in `transfer`.
        if function == WRITE {
            lent.push(bytes(c, a[1], a[2]));
        }
        card.calls
            .push((function, numbers.map(|i| a[i]).collect(), lent.clone()));
        let n = card.calls.len() - 1;
        match card.fault {
            Fault::PowerCut(at) if at == n => c.pc = POWER_CUT,
            Fault::Error(at, error) if at == n => {
                card.pending = Some((Work::Done(error, 0), false))
            }
            _ if matches!(function, READ | WRITE) => {
                card.pending = Some((Work::Transfer(function, a[1], a[2]), false));
            }
            _ => {
                let (error, detail) = work(c, &mut card, function, a, lent);
                card.pending = Some((Work::Done(error, detail), false));
            }
        }
        // No caller reads the answer.
        0x5a5a
    };
    CARD.with(|kept| *kept.borrow_mut() = Some(card));
}

/// The card's state: busy once, then done. A read or a write takes place at the end.
fn sync(c: &mut Cpu, card: &mut Card, a: [u32; 4]) -> u64 {
    let (status, detail, error) = match card.pending.take() {
        None => (0, 0, 0),
        Some((work, false)) => {
            card.pending = Some((work, true));
            (1, 0, 0)
        }
        Some((Work::Done(error, detail), true)) => (2, detail, error),
        Some((Work::Transfer(function, at, size), true)) => {
            let (error, detail) = transfer(c, card, function, at, size);
            (2, detail, error)
        }
    };
    c.bus.write32(a[0], status);
    c.bus.write32(a[1], detail);
    u64::from(error)
}

/// Read or write the open file: the error and the detail.
fn transfer(c: &mut Cpu, card: &mut Card, function: u32, at: u32, size: u32) -> (u32, u32) {
    let Some((dir, name, position)) = &mut card.open else {
        return (NOT_FOUND, 0);
    };
    let files = card.files.get_mut(dir);
    let file = files.and_then(|files| files.get_mut(name));
    let file = file.expect("the open file");
    let end = *position + size as usize;
    if function == WRITE {
        file.resize(file.len().max(end), 0);
        file[*position..end].copy_from_slice(&bytes(c, at, size));
        *position = end;
        return (0, size);
    }
    let from = file.get(*position..).unwrap_or_default();
    let from = &from[..from.len().min(size as usize)];
    if from.is_empty() {
        return (END_OF_FILE, 0);
    }
    put(c, at, from);
    *position += from.len();
    (0, from.len() as u32)
}

/// Do any other driver call: its error and its detail.
fn work(
    c: &mut Cpu,
    card: &mut Card,
    function: u32,
    a: [u32; 4],
    lent: Vec<Vec<u8>>,
) -> (u32, u32) {
    const HANDLE: u32 = 5;
    const CREATES: u32 = 0x200;
    let mut lent = lent.into_iter();
    let mut next = || lent.next().expect("a text");
    match function {
        // Whether a directory's name ends as asked, after a `*`.
        0 => {
            let pattern = next();
            let end = pattern.strip_prefix(b"*").expect("a pattern");
            let mut names = card.files.keys();
            card.found = names.find(|name| name.ends_with(end)).cloned();
            (0, card.found.is_some().into())
        }
        // The free space in bytes, and the free entries.
        0x4 => (0, 1000 << 10),
        0x8 => (0, 1000),
        0x14 => {
            let [dir, name] = [next(), next()];
            let Some(files) = card.files.get_mut(&dir) else {
                return (NOT_FOUND, 0);
            };
            if a[3] & CREATES != 0 {
                files.insert(name.clone(), Vec::new());
            } else if !files.contains_key(&name) {
                return (NOT_FOUND, 0);
            }
            card.open = Some((dir, name, 0));
            (0, HANDLE)
        }
        0x18 => {
            card.open = None;
            (0, 0)
        }
        0x1c => {
            card.files.entry(next()).or_default();
            (0, 0)
        }
        0x20 => {
            let [dir, name] = [next(), next()];
            let found = card
                .files
                .get_mut(&dir)
                .and_then(|files| files.remove(&name));
            (if found.is_some() { 0 } else { NOT_FOUND }, 0)
        }
        // The name of the directory that was found.
        0x40 => {
            let name = card.found.clone().unwrap_or_default();
            put(c, a[0], &[&name[..], b"\0"].concat());
            (0, 0)
        }
        // A directory with files in it stays.
        0x24 => {
            let dir = next();
            match card.files.get(&dir) {
                None => (NOT_FOUND, 0),
                Some(files) if !files.is_empty() => (NOT_EMPTY, 0),
                Some(_) => {
                    card.files.remove(&dir);
                    (0, 0)
                }
            }
        }
        0x30 => match &mut card.open {
            None => (NOT_FOUND, 0),
            Some((.., position)) => {
                *position = a[1] as usize;
                (0, a[1])
            }
        },
        _ => (0, 0),
    }
}

/// What a run leaves: the driver's calls, the card, each operation's answers and what it loaded.
#[derive(Debug, PartialEq)]
struct Outcome {
    calls: Vec<Call>,
    files: Files,
    answers: Vec<Vec<(u64, u32)>>,
    loaded: Vec<Vec<u8>>,
}

#[derive(Clone, Copy)]
enum Operation {
    Create(usize),
    Update(usize),
    Load,
    Delete,
}
use Operation::*;

/// `target(a0, a1)`: its answer, or `None` if the power went.
fn call(c: &mut Cpu, target: u32, args: [u32; 2]) -> Option<u64> {
    for r in [A0, A1, A2, A3] {
        c.g[r][0] = 0;
    }
    c.g[A0][0] = sx(args[0]);
    c.g[A1][0] = sx(args[1]);
    c.g[SP][0] = sx(difftest::SP);
    c.g[RA][0] = sx(RETURN);
    c.pc = target;
    call_indirect(c, target);
    if c.pc == POWER_CUT {
        return None;
    }
    assert_eq!(c.pc, RETURN);
    Some(c.g[V0][0])
}

/// The icon's size and the checksum `SLogin_VerifyIconChecksum` wants of it.
const ICON_BYTES: usize = 0x296e;
/// The last four bytes of [`icon`], chosen so that its CRC-32 is the game's icon checksum
/// (`0x0836c71d`).
const ICON_TAIL: [u8; 4] = [0x98, 0x5e, 0x49, 0x87];

/// An icon of our own that passes the icon check: a pattern, then [`ICON_TAIL`].
fn icon() -> Vec<u8> {
    let pattern = (0..ICON_BYTES as u32 - 4).map(|i| (i.wrapping_mul(0x9e37_79b1) >> 24) as u8);
    pattern.chain(ICON_TAIL).collect()
}

/// What the login and its card layer read from the executable, which the synthetic image does
/// not hold: the two interfaces' method tables, the cipher key, the save's names and title, the
/// card layer's handler tables, the record store's sentinel and the start values of the login's
/// small globals. The method and handler tables point at the game's own functions.
/// The switch tables of the login's steps: the arms of each case, which both sides read (the
/// typed ones map each arm to its result). Only the oracle's runs lay the real ones over the
/// image, so a replay would jump to hash words without these.
fn switch_tables(c: &mut Cpu) {
    // `SLogin_StepUpdate`: the arm of each step state.
    let update = [
        0x003f_7030,
        0x003f_70a0,
        0x003f_7134,
        0x003f_7150,
        0x003f_6fec,
        0x003f_7148,
    ];
    difftest::put_words(c, 0x0049_7080, &update);
    // `SLogin_SetStep`: the step's done callback, then its error callback, for steps 0 to 8.
    let mut done = [0x003f_7b2c; 9];
    done[6..].copy_from_slice(&[0x003f_7b3c, 0x003f_7b4c, 0x003f_7b3c]);
    difftest::put_words(c, 0x0049_70c0, &done);
    let mut error = [0x003f_7b94; 9];
    error[6..].copy_from_slice(&[0x003f_7ba0, 0x003f_7bac, 0x003f_7ba0]);
    difftest::put_words(c, 0x0049_70f0, &error);
    // `SLogin_InitStepFuncs`: the step function of each step.
    let funcs = [
        0x003f_7c90,
        0x003f_7ca4,
        0x003f_7cb8,
        0x003f_7ccc,
        0x003f_7ce0,
        0x003f_7cf4,
        0x003f_7d08,
        0x003f_7d08,
        0x003f_7d1c,
    ];
    difftest::put_words(c, 0x0049_7120, &funcs);
    // `SLogin_MapStoreError`: 0x73 store errors; those not listed give 0x18 (0x3f81f4).
    let mut store = [0x003f_81f4; 0x73];
    for (error, arm) in [
        (0, 0x003f_819c),
        (1, 0x003f_81d4),
        (2, 0x003f_81dc),
        (3, 0x003f_81c4),
        (4, 0x003f_81e4),
        (6, 0x003f_81ec),
        (7, 0x003f_81c4),
        (9, 0x003f_81cc),
        (103, 0x003f_81ac),
        (104, 0x003f_81a4),
        (107, 0x003f_81ec),
        (108, 0x003f_81bc),
        (110, 0x003f_81c4),
        (114, 0x003f_81b4),
    ] {
        store[error] = arm;
    }
    difftest::put_words(c, 0x0049_7150, &store);
    // `SLoginMc_CreateStep`: the arm of each of its 26 states.
    let mut create = [0x003f_ae30; 26];
    create[..17].copy_from_slice(&[
        0x003f_a978,
        0x003f_aa28,
        0x003f_aa78,
        0x003f_aac8,
        0x003f_ab4c,
        0x003f_abe4,
        0x003f_ac1c,
        0x003f_ac30,
        0x003f_ac40,
        0x003f_ac78,
        0x003f_acb0,
        0x003f_ad00,
        0x003f_ad48,
        0x003f_ab80,
        0x003f_ae30,
        0x003f_abb4,
        0x003f_abc4,
    ]);
    create[25] = 0x003f_ad90;
    difftest::put_words(c, 0x0049_7430, &create);
    // `SLoginMc_DeleteStep`: the arm of each of its 26 states.
    let mut delete = [0x003f_b254; 26];
    delete[..2].copy_from_slice(&[0x003f_aed0, 0x003f_af98]);
    delete[17..21].copy_from_slice(&[0x003f_b15c, 0x003f_b00c, 0x003f_b080, 0x003f_b0f0]);
    delete[25] = 0x003f_b1d4;
    difftest::put_words(c, 0x0049_74a0, &delete);
}

fn game_data(c: &mut Cpu) {
    switch_tables(c);
    // The CRC-32 interface: start, stop, started, reset, update, finish, digest size.
    let crc = [
        0x003f_b3a0,
        0x003f_b430,
        0x003f_b480,
        0x003f_b490,
        0x003f_b4c0,
        0x003f_b558,
        0x003f_b5b0,
    ];
    difftest::put_words(c, 0x0049_7508, &crc);
    // The XOR cipher interface: start, stop, started, set key, encrypt, decrypt, rewind.
    let cipher = [
        0x003f_b5f8,
        0x003f_b620,
        0x003f_b640,
        0x003f_b650,
        0x003f_b6a0,
        0x003f_b730,
        0x003f_b7c0,
    ];
    difftest::put_words(c, 0x0049_7528, &cipher);
    // The CRC state: no table yet.
    difftest::put_words(c, 0x0045_1518, &[0; 5]);
    // The card layer's step handlers by operation: none, create, delete, open (each for any
    // unit, then for one), close, seek/write/read, the three cleanups.
    const NONE: u32 = 0x003f_8c30;
    const OPEN: u32 = 0x003f_8c38;
    const TRANSFER: u32 = 0x003f_8ef8;
    const CLOSE: u32 = 0x003f_8ff0;
    const CLEANUP: u32 = 0x003f_9130;
    const CREATE: u32 = 0x003f_a8f8;
    const DELETE: u32 = 0x003f_ae50;
    let ops = [
        NONE, CREATE, DELETE, OPEN, CREATE, DELETE, OPEN, CLOSE, TRANSFER, TRANSFER, TRANSFER,
        CLEANUP, CLEANUP, CLEANUP,
    ];
    difftest::put_words(c, 0x0045_1468, &ops);
    // Its result checks by request state.
    const ANY: u32 = 0x003f_87f8;
    const UNIT: u32 = 0x003f_8800;
    const SEARCH: u32 = 0x003f_8838;
    const MOVED: u32 = 0x003f_8880;
    const FLUSHED: u32 = 0x003f_8908;
    const CLOSED: u32 = 0x003f_8968;
    const RELEASED: u32 = 0x003f_89c8;
    const MKDIR: u32 = 0x003f_8a08;
    const OPENED: u32 = 0x003f_8a58;
    const DELETED: u32 = 0x003f_8ac0;
    const RMDIR: u32 = 0x003f_8b28;
    const FREE: u32 = 0x003f_8b78;
    const SPACE: u32 = 0x003f_8bb0;
    const STATE_23: u32 = 0x003f_8be8;
    let states = [
        ANY, UNIT, SEARCH, FREE, SPACE, MKDIR, OPENED, MOVED, FLUSHED, CLOSED, OPENED, MOVED,
        FLUSHED, CLOSED, OPENED, MOVED, FLUSHED, CLOSED, RMDIR, DELETED, DELETED, DELETED, OPENED,
        STATE_23, FLUSHED, CLOSED, RELEASED, MOVED, MOVED, MOVED,
    ];
    difftest::put_words(c, 0x0045_14a0, &states);
    // `SLogin_OnStepDone`'s targets, the card layer's unit split targets and the store's
    // alignment arm (switch tables: the oracle runs lay them over the image as well).
    let step_done = [
        0x003f_7258,
        0x003f_7260,
        0x003f_7288,
        0x003f_7298,
        0x003f_7290,
        0x003f_7298,
    ];
    difftest::put_words(c, 0x0049_70a0, &step_done);
    let split = [
        0x003f_a72c,
        0x003f_a738,
        0x003f_a748,
        0x003f_a750,
        0x003f_a758,
        0x003f_a768,
        0x003f_a778,
        0x003f_a784,
    ];
    difftest::put_words(c, 0x0049_73e0, &split);
    difftest::put_words(c, 0x0049_7580, &[0x003f_b884; 5]);
    // The cipher key, the save's title, names and directory prefix, `icon.sys`'s magic, the
    // search pattern's lead and the store's name.
    difftest::put_c_str(c, 0x0049_7060, "Copyright Electronic Arts");
    difftest::put_c_str(c, 0x0049_7390, "EA Login");
    difftest::put_c_str(c, 0x0049_73a0, "view.ico");
    difftest::put_c_str(c, 0x0049_7400, "PSCD10088");
    difftest::put_c_str(c, 0x0049_7410, "view.ico");
    difftest::put_c_str(c, 0x0049_7420, "icon.sys");
    difftest::put_c_str(c, 0x004a_4bc8, "slogin");
    difftest::put_c_str(c, 0x004a_4bd0, "PS2D");
    difftest::put_c_str(c, 0x004a_4be0, "*");
    // The ASCII symbols' Shift-JIS second bytes (`SLoginMc_AsciiToSjis`).
    const SJIS: [u8; 33] = [
        0x40, 0x49, 0x68, 0x94, 0x90, 0x93, 0x95, 0x66, 0x69, 0x6a, 0x96, 0x7b, 0x43, 0x7c, 0x44,
        0x5e, 0x46, 0x47, 0x71, 0x81, 0x72, 0x48, 0x97, 0x6d, 0x8f, 0x6e, 0x4f, 0x51, 0x65, 0x6f,
        0x62, 0x70, 0x50,
    ];
    put(c, 0x0049_73b0, &SJIS);
    // The record store's block sentinel.
    put(c, 0x0049_7550, b"TAG SENTINEL");
    // Not started, no session, no card request or driver, no key, the cipher stopped (4).
    difftest::put_words(c, 0x004a_4bc0, &[0, 0]);
    difftest::put_words(c, 0x004a_4bd8, &[0, 0]);
    difftest::put_words(c, 0x004a_4be4, &[0, 0, 0, 4]);
    put(c, ICON, &icon());
}

fn play(operations: &[Operation], files: &Files, typed: bool, fault: Fault) -> Outcome {
    let mut c = difftest::fresh();
    difftest::elf_image(&mut c);
    game_data(&mut c);
    c.g[GP][0] = sx(GAME_GP);
    c.hooks.miss = driver;
    // Memory that nobody wrote has something in it.
    for at in (HEAP..HEAP + HEAP_SIZE).step_by(4) {
        c.bus.write32(at, 0xcdcd_cdcd);
    }
    for at in (difftest::SP - 0x4000..difftest::SP).step_by(4) {
        c.bus.write32(at, 0xcdcd_cdcd);
    }
    for n in 0..FUNCTIONS {
        c.bus.write32(DRIVER + 4 * n, DRIVER_CALL + 4 * n);
    }
    c.bus.write32(SETTINGS, DRIVER);
    c.bus.write32(SETTINGS + 4, 1);
    arm();
    HEAP_USED.set(0);
    TYPED.set(typed);
    let card = Card {
        files: files.clone(),
        found: None,
        open: None,
        pending: None,
        calls: Vec::new(),
        fault,
    };
    CARD.with(|kept| *kept.borrow_mut() = Some(card));
    let mut answers = Vec::new();
    let mut loaded = Vec::new();
    call(&mut c, LOGIN_INIT, [SETTINGS, 0]).expect("the start does not use the card");
    for &operation in operations {
        let Some(answer) = run(&mut c, operation) else {
            break;
        };
        answers.push(answer);
        loaded.push(bytes(&mut c, LOADED, 34));
    }
    let card = CARD.take().expect("a card");
    Outcome {
        calls: card.calls,
        files: card.files,
        answers,
        loaded,
    }
}

/// Start `operation` and poll it to its end, and once more. The answers and states, or `None` if
/// the power went.
fn run(c: &mut Cpu, operation: Operation) -> Option<Vec<(u64, u32)>> {
    if let Create(n) | Update(n) = operation {
        put(c, NEW, ACCOUNTS[n]);
    }
    put(c, LOADED, &[0; 34]);
    let start = match operation {
        Create(_) => call(c, LOGIN_CREATE, [ICON, NEW]),
        Update(_) => call(c, LOGIN_UPDATE, [NEW, 0]),
        Load => call(c, LOGIN_LOAD, [LOADED, 0]),
        Delete => call(c, LOGIN_DELETE, [0, 0]),
    };
    let mut answers = vec![(start?, 0)];
    for _ in 0..600 {
        c.bus.write32(STATE, 0xcdcd_cdcd);
        let answer = call(c, LOGIN_POLL, [STATE, 0])?;
        let state = c.bus.read32(STATE);
        answers.push((answer, state));
        if answer != 0 || state != 1 && state != 0 {
            let answer = call(c, LOGIN_POLL, [STATE, 0])?;
            answers.push((answer, c.bus.read32(STATE)));
            return Some(answers);
        }
    }
    panic!("the operation does not end");
}

const EVERYTHING: &[Operation] = &[
    Create(0),
    Load,
    Update(1),
    Load,
    Create(0),
    Delete,
    Load,
    Delete,
];

fn both(operations: &[Operation], files: &Files, fault: Fault) -> Outcome {
    let old = play(operations, files, false, fault);
    let typed = play(operations, files, true, fault);
    for (n, (old, typed)) in old.calls.iter().zip(&typed.calls).enumerate() {
        assert_eq!(old, typed, "{fault:?}: call {n}");
    }
    assert_eq!(old, typed, "{fault:?}");
    typed
}

/// The state of an operation that ended well.
const FINISHED: (u64, u32) = (0, 2);

fn ends(outcome: &Outcome) -> Vec<(u64, u32)> {
    let ends = outcome.answers.iter();
    ends.map(|answers| answers[answers.len() - 2]).collect()
}

#[test]
fn a_save_from_create_to_delete() {
    let done = both(EVERYTHING, &Files::new(), Fault::None);
    let ends = ends(&done);
    assert_eq!(ends[..4], [FINISHED; 4]);
    assert_ne!(ends[4].0, 0, "the save is there already");
    assert_eq!(ends[5], FINISHED);
    assert_ne!(ends[6].0, 0, "the save is gone");
    assert_ne!(ends[7].0, 0, "the save is gone");
    assert_eq!(done.loaded[1], ACCOUNTS[0]);
    assert_eq!(done.loaded[3], ACCOUNTS[1]);
    assert_eq!(done.files, Files::new());

    let created = both(&EVERYTHING[..1], &Files::new(), Fault::None).files;
    let [(_, files)] = &Vec::from_iter(created)[..] else {
        panic!("one directory");
    };
    let sizes = files.values().map(Vec::len);
    assert_eq!(files.len(), 3);
    assert!(sizes.clone().any(|size| size == 0x3c4), "icon.sys");
    assert!(sizes.clone().any(|size| size == 0x296e), "view.ico");
}

/// Every call at which `fault` can strike, from each start.
fn at_every_call(fault: impl Fn(usize) -> Fault) {
    let total = play(EVERYTHING, &Files::new(), false, Fault::None)
        .calls
        .len();
    assert!(total > 60, "{total} calls");
    for n in 0..total {
        let outcome = both(EVERYTHING, &Files::new(), fault(n));
        assert!(outcome.calls.len() > n);
    }
}

#[test]
fn the_power_goes_at_every_call() {
    at_every_call(Fault::PowerCut);
}

#[test]
fn no_card_at_every_call() {
    at_every_call(|n| Fault::Error(n, ERRORS[0]));
}

#[test]
fn not_found_at_every_call() {
    at_every_call(|n| Fault::Error(n, ERRORS[1]));
}

#[test]
fn a_full_card_at_every_call() {
    at_every_call(|n| Fault::Error(n, ERRORS[2]));
}

#[test]
fn an_unknown_error_at_every_call() {
    at_every_call(|n| Fault::Error(n, ERRORS[3]));
}

/// A save with one wrong byte, at each place in its data file.
#[test]
fn a_damaged_save() {
    let files = play(&EVERYTHING[..1], &Files::new(), false, Fault::None).files;
    let (dir, saved) = files.first_key_value().expect("a directory");
    let data = saved
        .keys()
        .find(|name| *name == dir)
        .expect("the data file");
    for at in 0..saved[data].len() {
        let mut files = files.clone();
        files.get_mut(dir).unwrap().get_mut(data).unwrap()[at] ^= 0x10;
        both(&[Load, Update(1), Load], &files, Fault::None);
    }
    // One that ends early.
    for size in (0..saved[data].len()).step_by(4) {
        let mut files = files.clone();
        files
            .get_mut(dir)
            .unwrap()
            .get_mut(data)
            .unwrap()
            .truncate(size);
        both(&[Load, Update(1), Load], &files, Fault::None);
    }
}

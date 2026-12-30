//! Native rider biography pages. Shared UI fields retain their legacy layout.
//! Labels, picture names and table snapshots are Rust-owned values.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PAD_MASK: u32 = 0x15;
const BIO_SCREEN: u32 = 0x40;
const BIO_CHARACTER: u32 = 0x44;
const BIO_RIDER: u32 = 0x48;
const BIO_PAGE: u32 = 0x4c;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_MANAGER: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const PREVIOUS_STATE_SLOT: u32 = 0x28;
const RIDER_VTABLE: u32 = 0x0c;
const RIDER_RESET_SLOT: u32 = 0x10;
const WIDGET_DATA: u32 = 0x18;
const WIDGET_PAGE: u32 = 0x319;

const STR_HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const SHOW_OBJECT: u32 = 0x0039_e948;
const HIDE_OBJECT: u32 = 0x0039_e8b8;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const CHARACTER_NAME: u32 = 0x0014_eec8;
const SCROLL_CLEAR: u32 = 0x003a_18c0;
const SCROLL_SET_TEXT: u32 = 0x003a_1f18;
const STATE_CTOR: u32 = 0x0039_e2a0;
const PLAYER_PAD_MASK: u32 = 0x001a_1cd0;
const SWITCH_STATE: u32 = 0x0039_f400;
const ADD_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const ADD_ENTRY: u32 = 0x0039_a568;
const GET_CHARACTER: u32 = 0x0014_7488;
const SET_TEXT: u32 = 0x003a_1000;

const FILL_BIO: u32 = 0x0019_1228;
const SHOW_PAGE: u32 = 0x0019_0a08;
const SHOW_RIDER_IMAGE: u32 = 0x0019_0cd8;
const FILL_DNA: u32 = 0x0019_0de0;
const FILL_FAVES: u32 = 0x0019_0f48;
const FILL_QNA: u32 = 0x0019_10c0;

const BIO_OBJECT_NAME: u32 = 0x0045_e438;
const RULE_SELECT_VTABLE: u32 = 0x0046_b090;
const BIO_SCREEN_NAME: u32 = 0x0045_e398;
const BIO_LIST_NAME: u32 = 0x0045_e3a8;
const PAGE_LABELS: [u32; 4] = [0x0045_e3b8, 0x0045_e3c8, 0x0045_e3d8, 0x0045_e3e8];
const PAGE_OBJECTS: [u32; 9] = [
    0x0045_e3f8,
    0x004a_1610,
    0x0045_e408,
    0x0045_e418,
    0x0045_e428,
    0x004a_1618,
    0x0045_e438,
    0x0045_e450,
    0x0045_e460,
];
const PICTURE_NAMES: u32 = 0x0045_e470;
const DNA_NAMES: u32 = 0x0045_e998;
const FAVES_NAMES: u32 = 0x0045_f2d0;
const QNA_NAMES: u32 = 0x0045_f730;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(
        c,
        target,
        &Args::whole_zeroed(&args[..args.len().min(4)], 4),
    )?
    .v0)
}

fn string_bytes(c: &mut Cpu, mut address: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
        address = address.wrapping_add(1);
    }
}

pub fn fill_bio_info(c: &mut Cpu, this: u64) -> Flow {
    let hash = gcall_wide(c, STR_HASH, &[BIO_OBJECT_NAME as u64])?;
    let screen = c.lw(field(this, BIO_SCREEN));
    let text = gcall_wide(c, FIND_OBJECT, &[screen, hash])?;
    if text != 0 {
        let backend = gcall_wide(c, GET_BE, &[])?;
        let interface = gcall_wide(c, GET_INTERFACE, &[backend, 2])?;
        let rider = c.lw(field(this, BIO_RIDER));
        let name = gcall_wide(c, CHARACTER_NAME, &[interface, rider, 0])?;
        let mut label = b"kT_FULLBIO1".to_vec();
        label.extend(string_bytes(c, name as u32));
        gcall_wide(c, SCROLL_CLEAR, &[text])?;
        let hash = sx(str_hash_bytes(&label));
        gcall_wide(c, SCROLL_SET_TEXT, &[text, hash])?;
    }
    Ok(())
}

fn fill_bio_info_a(c: &mut Cpu) {
    adapt(c, fill_bio_info_a_entry)
}

fn fill_bio_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fill_bio_info(c, this)?;
    Ok(Out::VOID)
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match message {
        6 => {
            let engine = c.lw(field(this, STATE_ENGINE));
            let data = c.lw(field(widget, WIDGET_DATA));
            let custom = c.lw(field(engine, ENGINE_CUSTOM));
            let table = c.lw(field(custom, CUSTOM_VTABLE)) as u32;
            let delta = c.lh(table.wrapping_add(PREVIOUS_STATE_SLOT)) as u32;
            let target = c.lw(table.wrapping_add(PREVIOUS_STATE_SLOT + 4)) as u32;
            let adjusted = sx((custom as u32).wrapping_add(delta));
            let next = gcall_wide(c, target, &[adjusted, this, data, custom])?;
            if next != 0 {
                let engine = c.lw(field(this, STATE_ENGINE));
                let manager = sx(field(engine, ENGINE_STATE_MANAGER));
                gcall_wide(c, SWITCH_STATE, &[manager, next])?;
            }
        }
        9 => {
            let page = c.lbu(field(widget, WIDGET_PAGE));
            c.sw(field(this, BIO_PAGE), page);
            gcall_wide(c, SHOW_PAGE, &[this])?;
        }
        _ => {}
    }
    Ok(())
}

fn on_widget_action_a(c: &mut Cpu) {
    let (this, widget, message) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if on_widget_action(c, this, widget, message).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn rule_select_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    gcall_wide(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, BIO_RIDER), 0);
    c.sb(field(this, BIO_CHARACTER), 0);
    c.sw(field(this, STATE_VTABLE), RULE_SELECT_VTABLE as u64);
    let engine = c.lw(field(this, STATE_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let mask = gcall_wide(c, PLAYER_PAD_MASK, &[custom, 0])?;
    c.sb(field(this, STATE_PAD_MASK), mask);
    c.sw(field(this, STATE_KIND), 0x14);
    Ok(this)
}

fn rule_select_ctor_a(c: &mut Cpu) {
    let (this, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = rule_select_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = gcall_wide(c, STR_HASH, &[BIO_SCREEN_NAME as u64])?;
    let screen = gcall_wide(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, BIO_SCREEN), screen);
    if screen != 0 {
        gcall_wide(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    let hash = gcall_wide(c, STR_HASH, &[BIO_LIST_NAME as u64])?;
    let screen = c.lw(field(this, BIO_SCREEN));
    let list = gcall_wide(c, FIND_OBJECT, &[screen, hash])?;
    if list != 0 {
        for label in PAGE_LABELS {
            let hash = gcall_wide(c, STR_HASH, &[label as u64])?;
            gcall_wide(c, ADD_ENTRY, &[list, hash, 0])?;
        }
    }
    let backend = gcall_wide(c, GET_BE, &[])?;
    let rider = gcall_wide(c, GET_INTERFACE, &[backend, 1])?;
    let character = c.lb(field(this, BIO_CHARACTER));
    let page = gcall_wide(c, GET_CHARACTER, &[rider, character])?;
    c.sw(field(this, BIO_RIDER), page);
    let table = c.lw(field(rider, RIDER_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(RIDER_RESET_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(RIDER_RESET_SLOT + 4)) as u32;
    gcall_wide(c, target, &[sx((rider as u32).wrapping_add(delta))])?;
    c.sw(field(this, BIO_PAGE), 0);
    gcall_wide(c, SHOW_PAGE, &[this])?;
    gcall_wide(c, SHOW_RIDER_IMAGE, &[this])?;
    Ok(())
}

fn init_a(c: &mut Cpu) {
    adapt(c, init_a_entry)
}

fn init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    init(c, this)?;
    Ok(Out::VOID)
}

pub fn show_page(c: &mut Cpu, this: u64) -> Flow {
    let page = c.lw(field(this, BIO_PAGE));
    let (visible, fill) = match page {
        0 => (
            [true, true, false, false, false, false, false, true, true],
            FILL_DNA,
        ),
        1 => (
            [false, false, true, true, false, false, false, true, true],
            FILL_FAVES,
        ),
        2 => (
            [false, false, false, false, true, true, false, false, false],
            FILL_QNA,
        ),
        3 => (
            [false, false, false, false, false, false, true, false, false],
            FILL_BIO,
        ),
        _ => return Ok(()),
    };
    for (name, visible) in PAGE_OBJECTS.into_iter().zip(visible) {
        let target = if visible { SHOW_OBJECT } else { HIDE_OBJECT };
        gcall_wide(c, target, &[this, name as u64])?;
    }
    gcall_wide(c, fill, &[this])?;
    Ok(())
}

fn show_page_a(c: &mut Cpu) {
    adapt(c, show_page_a_entry)
}

fn show_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    show_page(c, this)?;
    Ok(Out::VOID)
}

pub fn show_rider_image(c: &mut Cpu, this: u64) -> Flow {
    let names = std::array::from_fn::<_, 10, _>(|i| c.lw(PICTURE_NAMES + 4 * i as u32) as u32);
    for (index, name) in names.into_iter().enumerate() {
        let mut framed_name = string_bytes(c, name);
        framed_name.extend_from_slice(b"_s");
        let selected = c.lw(field(this, BIO_RIDER));
        let target = if selected == index as u64 {
            SHOW_OBJECT
        } else {
            HIDE_OBJECT
        };
        gcall_wide(c, target, &[this, sx(name)])?;
        if target == SHOW_OBJECT {
            crate::text_support::state_show_object_bytes(c, this, &framed_name)?;
        } else {
            crate::text_support::state_hide_object_bytes(c, this, &framed_name)?;
        }
    }
    Ok(())
}

fn show_rider_image_a(c: &mut Cpu) {
    adapt(c, show_rider_image_a_entry)
}

fn show_rider_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    show_rider_image(c, this)?;
    Ok(Out::VOID)
}

// Only rider ids 0..10 have table rows. The old out-of-range access escaped its
// stack snapshot into unrelated locals/spills; there is no biography row to preserve.
fn checked_rider_page(c: &mut Cpu, this: u64, entry: u32) -> Result<usize, Unwound> {
    let rider = c.lw(field(this, BIO_RIDER)) as u32;
    if rider < 10 {
        Ok(rider as usize)
    } else {
        (c.hooks.fatal)(c, entry, "invalid rider biography table page");
        Err(Unwound)
    }
}

fn fill_rows<const ROWS: usize>(
    c: &mut Cpu,
    this: u64,
    names: &[[u32; ROWS]; 10],
    prefix: &[u8],
    entry: u32,
) -> Flow {
    for row in 0..ROWS {
        let mut label = prefix.to_vec();
        label.extend_from_slice((row as i32 + 1).to_string().as_bytes());
        let hash = sx(str_hash_bytes(&label));
        let screen = c.lw(field(this, BIO_SCREEN));
        let text = gcall_wide(c, FIND_OBJECT, &[screen, hash])?;
        if text != 0 {
            let rider = checked_rider_page(c, this, entry)?;
            let page = &names[rider];
            let hash = gcall_wide(c, STR_HASH, &[sx(page[row])])?;
            gcall_wide(c, SET_TEXT, &[text, hash])?;
        }
    }
    Ok(())
}

fn snapshot_names<const ROWS: usize>(c: &mut Cpu, table: u32) -> [[u32; ROWS]; 10] {
    std::array::from_fn(|page| {
        std::array::from_fn(|row| c.lw(table + 4 * (page * ROWS + row) as u32) as u32)
    })
}

pub fn fill_dna(c: &mut Cpu, this: u64) -> Flow {
    let names = snapshot_names::<8>(c, DNA_NAMES);
    fill_rows(c, this, &names, b"DNA", FILL_DNA)
}

fn fill_dna_a(c: &mut Cpu) {
    adapt(c, fill_dna_a_entry)
}

fn fill_dna_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fill_dna(c, this)?;
    Ok(Out::VOID)
}

pub fn fill_faves(c: &mut Cpu, this: u64) -> Flow {
    let names = snapshot_names::<12>(c, FAVES_NAMES);
    fill_rows(c, this, &names, b"FAVES", FILL_FAVES)
}

fn fill_faves_a(c: &mut Cpu) {
    adapt(c, fill_faves_a_entry)
}

fn fill_faves_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fill_faves(c, this)?;
    Ok(Out::VOID)
}

pub fn fill_qna(c: &mut Cpu, this: u64) -> Flow {
    let names = snapshot_names::<4>(c, QNA_NAMES);
    fill_rows(c, this, &names, b"QNA", FILL_QNA)
}

fn fill_qna_a(c: &mut Cpu) {
    adapt(c, fill_qna_a_entry)
}

fn fill_qna_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fill_qna(c, this)?;
    Ok(Out::VOID)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (FILL_BIO, fill_bio_info_a, "cFEStateRiderBio_fillBioInfo"),
    (
        0x0019_12d0,
        on_widget_action_a,
        "cFEStateRiderBio_OnWidgetAction",
    ),
    (0x0019_1360, rule_select_ctor_a, "cFEStateRuleSelect_ctor"),
    (0x0019_08c0, init_a, "cFEStateRiderBio_Init"),
    (SHOW_PAGE, show_page_a, "cFEStateRiderBio_ShowPage"),
    (
        SHOW_RIDER_IMAGE,
        show_rider_image_a,
        "cFEStateRiderBio_ShowRiderImage",
    ),
    (FILL_DNA, fill_dna_a, "cFEStateRiderBio_FillDNA"),
    (FILL_FAVES, fill_faves_a, "cFEStateRiderBio_FillFaves"),
    (FILL_QNA, fill_qna_a, "cFEStateRiderBio_FillQNA"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const SPRINTF: u32 = 0x0041_7828;
    const VFPRINTF: u32 = 0x0041_b658;
    const HASH_ELF: u32 = 0x0031_7618;
    const LIST_FIRST: u32 = 0x0039_7840;
    const IS_SENTINEL: u32 = 0x0039_7718;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const GATE: u32 = DATA + 0x3f044;
    const MAGIC: u32 = 0x6e12_0006;
    const BASE: u32 = DATA + 0x84000;
    const ENTRY: u32 = BASE;
    const SEED: u32 = BASE + 4;
    const COUNT: u32 = BASE + 8;
    const HASH_COUNT: u32 = BASE + 0x0c;
    const LOOKUP_COUNT: u32 = BASE + 0x10;
    const RESULT: u32 = BASE + 0x18;
    const UNWIND_AT: u32 = BASE + 0x20;
    const GUARD_ENTRY: u32 = BASE + 0x24;
    const GUARD_CALLS: u32 = BASE + 0x28;
    const STATE: u32 = BASE + 0x100;
    const ENGINE: u32 = BASE + 0x300;
    const ENGINE2: u32 = BASE + 0x400;
    const CUSTOM: u32 = BASE + 0x500;
    const TABLE: u32 = BASE + 0x600;
    const RIDER: u32 = BASE + 0x700;
    const RIDER_TABLE: u32 = BASE + 0x800;
    const SCREEN: u32 = BASE + 0x900;
    const SCREEN2: u32 = BASE + 0xa00;
    const SENTINEL: u32 = BASE + 0xa80;
    const WIDGET: u32 = BASE + 0xb00;
    const FOUND: u32 = BASE + 0xf00;
    const STRINGS: u32 = BASE + 0x1000;
    const OBJECT_TABLE: u32 = BASE + 0x1700;
    const JOURNAL: u32 = BASE + 0x1800;
    const PREVIOUS_STATE: u32 = 0x001a_16c0;
    const RESET_SLOTS: u32 = 0x0014_5b20;

    #[derive(Default)]
    struct ProducerTrace {
        captured: usize,
        depth: usize,
        internal: Vec<std::ops::Range<usize>>,
        mapping: bool,
        cursor: usize,
    }

    fn internal_call(c: &mut Cpu, target: u32, args: &[u64; 4]) -> bool {
        let stack = difftest::SP - 0x1000..difftest::SP;
        match c.bus.read32(ENTRY) {
            FILL_BIO | FILL_DNA | FILL_FAVES | FILL_QNA => {
                target == SPRINTF || (target == STR_HASH && stack.contains(&(args[0] as u32)))
            }
            SHOW_RIDER_IMAGE => {
                target == SPRINTF
                    || (target == STR_HASH && stack.contains(&(args[0] as u32)))
                    || (matches!(target, SHOW_OBJECT | HIDE_OBJECT)
                        && stack.contains(&(args[1] as u32)))
            }
            _ => false,
        }
    }

    fn compose_producer(c: &mut Cpu, target: u32) {
        // Keep the entire argument trace. Its parallel cycle vector gives exact indices
        // of a producer's private subtree, without guessing which libc helpers it calls.
        let preceding = ssx3_ee_rt::prof::trace::take_cycles().len();
        let start = {
            let trace = c.state::<ProducerTrace>();
            trace.captured += preceding;
            trace.depth += 1;
            trace
                .captured
                .checked_sub(1)
                .expect("missing producer entry")
        };
        match target {
            SPRINTF => ssx3_game_base::difftest::fakes::deleted_body(c),
            STR_HASH => ssx3_game_base::difftest::fakes::deleted_body(c),
            SHOW_OBJECT => ssx3_game_base::difftest::fakes::deleted_body(c),
            HIDE_OBJECT => ssx3_game_base::difftest::fakes::deleted_body(c),
            _ => unreachable!(),
        }
        let nested = ssx3_ee_rt::prof::trace::take_cycles().len();
        let trace = c.state::<ProducerTrace>();
        trace.captured += nested;
        trace.depth -= 1;
        let end = if matches!(target, SPRINTF | STR_HASH) {
            trace.captured
        } else {
            // Only the visibility wrapper itself is internal. List_First, FindObject,
            // visibility and sentinel calls remain externally journalled.
            start + 1
        };
        trace.internal.push(start..end);
    }

    fn finish_trace(c: &mut Cpu) {
        let remaining = ssx3_ee_rt::prof::trace::take_cycles().len();
        let trace = c.state::<ProducerTrace>();
        trace.captured += remaining;
        trace.mapping = true;
    }

    fn map_producers(c: &mut Cpu, _: &[u64; 7]) -> fakes::Map {
        let trace = c.state::<ProducerTrace>();
        if !trace.mapping {
            return fakes::Map::Keep;
        }
        let index = trace.cursor;
        trace.cursor += 1;
        assert!(index < trace.captured);
        if trace.internal.iter().any(|range| range.contains(&index)) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    macro_rules! composed_pair {
        ($(($new:ident, $adapter:ident)),* $(,)?) => {$(
            fn $new(c: &mut Cpu) {
                $adapter(c);
                finish_trace(c);
            }
        )*};
    }

    composed_pair!(
        (new_bio, fill_bio_info_a),
        (new_image, show_rider_image_a),
        (new_dna, fill_dna_a),
        (new_faves, fill_faves_a),
        (new_qna, fill_qna_a),
    );

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn string(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for offset in 0..0x100 {
            let byte = c.bus.read8(address.wrapping_add(offset));
            if byte == 0 {
                return bytes;
            }
            bytes.push(byte);
        }
        panic!("unterminated fixture string at {address:#x}");
    }

    fn put_string(c: &mut Cpu, address: u32, value: &[u8]) {
        for (i, byte) in value.iter().copied().chain([0]).enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
    }

    fn next(c: &mut Cpu, address: u32) -> u32 {
        let value = c.bus.read32(address);
        c.bus.write32(address, value + 1);
        value
    }

    fn fake(c: &mut Cpu, target: u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        if internal_call(c, target, &args) {
            compose_producer(c, target);
            return;
        }
        if matches!(target, HASH_ELF | VFPRINTF) {
            assert!(c.state::<ProducerTrace>().depth > 0);
            match target {
                HASH_ELF => ssx3_game_base::difftest::fakes::deleted_body(c),
                VFPRINTF => ssx3_game_base::difftest::fakes::deleted_body(c),
                _ => unreachable!(),
            }
            return;
        }
        let entry = c.bus.read32(ENTRY);
        let seed = c.bus.read32(SEED);
        let n = next(c, COUNT);
        assert!(n < 96, "unbounded fixture at {target:#x}");
        let record = JOURNAL + n * 0x30;
        c.bus.write32(record, target);
        // All formats have one integer/string conversion (a2). None of these concrete
        // interfaces consumes t0-t3 or f14-f15. The raw shared journal is left untouched.
        fakes::fake_call(c, target);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        let answer = match target {
            STR_HASH => {
                let occurrence = next(c, HASH_COUNT);
                let bytes = string(c, args[0] as u32);
                let hash = bytes.iter().fold(0x811c_9dc5u32, |hash, byte| {
                    (hash ^ *byte as u32).wrapping_mul(0x0100_0193)
                });
                c.bus.write32(record + 4, hash);
                c.bus.write32(record + 8, bytes.len() as u32);
                c.bus.write32(
                    STATE + BIO_SCREEN,
                    if occurrence & 1 == 0 { SCREEN2 } else { SCREEN },
                );
                if occurrence == 0 && entry == 0x0019_08c0 {
                    c.bus.write32(STATE + STATE_ENGINE, ENGINE2);
                }
                wide(seed, hash)
            }
            FIND_OBJECT => {
                let occurrence = next(c, LOOKUP_COUNT);
                c.bus.write32(STATE + BIO_RIDER, (seed + occurrence) % 10);
                c.bus.write32(
                    STATE + BIO_SCREEN,
                    if occurrence & 1 == 0 { SCREEN2 } else { SCREEN },
                );
                let table = match entry {
                    FILL_DNA => Some((DNA_NAMES, 80)),
                    FILL_FAVES => Some((FAVES_NAMES, 120)),
                    FILL_QNA => Some((QNA_NAMES, 40)),
                    _ => None,
                };
                if let Some((table, count)) = table {
                    for index in 0..count {
                        c.bus.write32(table + 4 * index, STRINGS + 0x40);
                    }
                }
                if (seed + occurrence) % 3 == 0 || (entry == SHOW_RIDER_IMAGE && seed % 5 == 0) {
                    0
                } else {
                    wide(seed, FOUND)
                }
            }
            GET_BE => {
                c.bus.write32(STATE + BIO_RIDER, (seed + 3) % 10);
                wide(seed, CUSTOM)
            }
            GET_INTERFACE => {
                c.bus.write8(STATE + BIO_CHARACTER, 0x80 | seed as u8);
                wide(seed, RIDER)
            }
            CHARACTER_NAME => {
                c.bus.write64(record + 8, args[1]);
                if seed % 5 == 0 {
                    c.bus.write32(STATE + BIO_RIDER, 0x00ff_8041);
                    wide(seed, STATE + BIO_RIDER)
                } else {
                    wide(seed, STRINGS)
                }
            }
            SCROLL_CLEAR => {
                // sprintf copied the name before this external callback changed its source.
                put_string(c, STRINGS, b"Cleared");
                c.bus.write32(STATE + BIO_RIDER, 0x0044_4342);
                0
            }
            SCROLL_SET_TEXT | SET_TEXT => 0,
            STATE_CTOR => {
                for offset in 0..0x50 {
                    c.bus.write8((args[0] as u32).wrapping_add(offset), 0xa5);
                }
                c.bus.write32(field(args[0], STATE_ENGINE), args[1] as u32);
                wide(seed, STATE)
            }
            PLAYER_PAD_MASK => {
                let table = c.bus.read32(STATE + STATE_VTABLE);
                let rider = c.bus.read32(STATE + BIO_RIDER);
                let character = c.bus.read8(STATE + BIO_CHARACTER);
                c.bus.write32(record + 4, table);
                c.bus.write32(record + 8, rider);
                c.bus.write8(record + 12, character);
                wide(seed, 0xa500_0080 | seed)
            }
            ADD_SCREEN => {
                if seed & 1 == 0 {
                    0
                } else {
                    wide(seed, SCREEN)
                }
            }
            PLAY_FRAME | ADD_ENTRY => 0,
            GET_CHARACTER => {
                c.bus.write32(RIDER + RIDER_VTABLE, RIDER_TABLE + 0x40);
                (seed % 10) as u64
            }
            PREVIOUS_STATE => {
                c.bus.write32(STATE + STATE_ENGINE, ENGINE2);
                match (seed / 2) % 3 {
                    0 => 0,
                    1 => wide(seed, STATE + 0x80),
                    _ => 0x1234_5678_0000_0000,
                }
            }
            RESET_SLOTS => {
                let rider = c.bus.read32(STATE + BIO_RIDER);
                c.bus.write32(record + 4, rider);
                c.bus.write32(STATE + BIO_PAGE, 0x55);
                0
            }
            SHOW_OBJECT | HIDE_OBJECT => {
                let bytes = string(c, args[1] as u32);
                c.bus.write32(record + 4, bytes.len() as u32);
                c.bus.write32(
                    record + 8,
                    bytes
                        .iter()
                        .fold(0u32, |h, b| h.wrapping_mul(33) ^ *b as u32),
                );
                if entry == SHOW_RIDER_IMAGE {
                    c.bus.write32(STATE + BIO_RIDER, (seed + n) % 10);
                    for index in 0..10 {
                        c.bus.write32(PICTURE_NAMES + 4 * index, STRINGS + 0x40);
                    }
                    put_string(c, args[1] as u32, b"Changed");
                }
                0
            }
            LIST_FIRST => {
                if seed % 4 == 0 {
                    0
                } else {
                    SCREEN as u64
                }
            }
            IS_SENTINEL => (args[0] as u32 == SENTINEL) as u64,
            SET_VISIBLE => {
                c.bus.write64(record + 8, args[0]);
                c.bus.write64(record + 16, args[1]);
                c.bus.write32(STATE + BIO_RIDER, (seed + n) % 10);
                0
            }
            SHOW_PAGE | SHOW_RIDER_IMAGE | FILL_DNA | FILL_FAVES | FILL_QNA | FILL_BIO => {
                let page = c.bus.read32(STATE + BIO_PAGE);
                c.bus.write32(record + 4, page);
                0
            }
            SWITCH_STATE => {
                c.bus.write64(record + 8, args[1]);
                0
            }
            _ => panic!("unexpected fixture callee {target:#x}"),
        };
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! gated {
        ($(($name:ident, $previous:ident, $slot:path, $generated:path, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*
            fn install() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name);)*
            }
        };
    }

    gated!(
        (
            hash,
            P_HASH,
            ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            STR_HASH
        ),
        (
            hash_elf,
            P_HASH_ELF,
            ee::s10::OVERRIDE_00317618,
            ssx3_game_base::difftest::fakes::deleted_body,
            HASH_ELF
        ),
        (
            vfprintf,
            P_VFPRINTF,
            ee::s15::OVERRIDE_0041B658,
            ssx3_game_base::difftest::fakes::deleted_body,
            VFPRINTF
        ),
        (
            first,
            P_FIRST,
            ee::s13::OVERRIDE_00397840,
            ssx3_game_base::difftest::fakes::deleted_body,
            LIST_FIRST
        ),
        (
            sentinel,
            P_SENTINEL,
            ee::s13::OVERRIDE_00397718,
            ssx3_game_base::difftest::fakes::deleted_body,
            IS_SENTINEL
        ),
        (
            visible,
            P_VISIBLE,
            ee::s13::OVERRIDE_003A4A88,
            ssx3_game_base::difftest::fakes::deleted_body,
            SET_VISIBLE
        ),
        (
            find,
            P_FIND,
            ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            FIND_OBJECT
        ),
        (
            backend,
            P_BACKEND,
            ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_BE
        ),
        (
            interface,
            P_INTERFACE,
            ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_INTERFACE
        ),
        (
            name,
            P_NAME,
            ee::s01::OVERRIDE_0014EEC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            CHARACTER_NAME
        ),
        (
            format,
            P_FORMAT,
            ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            SPRINTF
        ),
        (
            clear,
            P_CLEAR,
            ee::s13::OVERRIDE_003A18C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            SCROLL_CLEAR
        ),
        (
            scroll_text,
            P_SCROLL_TEXT,
            ee::s13::OVERRIDE_003A1F18,
            ssx3_game_base::difftest::fakes::deleted_body,
            SCROLL_SET_TEXT
        ),
        (
            ctor,
            P_CTOR,
            ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            STATE_CTOR
        ),
        (
            pad,
            P_PAD,
            ee::s03::OVERRIDE_001A1CD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            PLAYER_PAD_MASK
        ),
        (
            switch,
            P_SWITCH,
            ee::s13::OVERRIDE_0039F400,
            ssx3_game_base::difftest::fakes::deleted_body,
            SWITCH_STATE
        ),
        (
            add_screen,
            P_ADD_SCREEN,
            ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            ADD_SCREEN
        ),
        (
            play,
            P_PLAY,
            ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            PLAY_FRAME
        ),
        (
            add_entry,
            P_ADD_ENTRY,
            ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            ADD_ENTRY
        ),
        (
            character,
            P_CHARACTER,
            ee::s01::OVERRIDE_00147488,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_CHARACTER
        ),
        (
            text,
            P_TEXT,
            ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            SET_TEXT
        ),
        (
            previous,
            P_PREVIOUS,
            ee::s03::OVERRIDE_001A16C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            PREVIOUS_STATE
        ),
        (
            reset,
            P_RESET,
            ee::s01::OVERRIDE_00145B20,
            ssx3_game_base::difftest::fakes::deleted_body,
            RESET_SLOTS
        ),
        (
            show,
            P_SHOW,
            ee::s13::OVERRIDE_0039E948,
            ssx3_game_base::difftest::fakes::deleted_body,
            SHOW_OBJECT
        ),
        (
            hide,
            P_HIDE,
            ee::s13::OVERRIDE_0039E8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            HIDE_OBJECT
        ),
        (
            page,
            P_PAGE,
            ee::s02::OVERRIDE_00190A08,
            ssx3_game_base::difftest::fakes::deleted_body,
            SHOW_PAGE
        ),
        (
            image,
            P_IMAGE,
            ee::s02::OVERRIDE_00190CD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            SHOW_RIDER_IMAGE
        ),
        (
            dna,
            P_DNA,
            ee::s02::OVERRIDE_00190DE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            FILL_DNA
        ),
        (
            faves,
            P_FAVES,
            ee::s02::OVERRIDE_00190F48,
            ssx3_game_base::difftest::fakes::deleted_body,
            FILL_FAVES
        ),
        (
            qna,
            P_QNA,
            ee::s02::OVERRIDE_001910C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            FILL_QNA
        ),
        (
            bio,
            P_BIO,
            ee::s02::OVERRIDE_00191228,
            ssx3_game_base::difftest::fakes::deleted_body,
            FILL_BIO
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        install();
        *c.state::<ProducerTrace>() = ProducerTrace::default();
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        for address in [COUNT, HASH_COUNT, LOOKUP_COUNT] {
            c.bus.write32(address, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(STATE + STATE_ENGINE, ENGINE);
        c.bus.write32(STATE + BIO_SCREEN, SCREEN);
        c.bus.write32(STATE + BIO_RIDER, seed % 10);
        c.bus.write32(STATE + BIO_PAGE, seed % 4);
        c.bus.write8(STATE + BIO_CHARACTER, seed as u8);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(SCREEN + 4, SCREEN2);
        c.bus.write32(SCREEN2 + 4, SENTINEL);
        c.bus.write32(FOUND + 8, OBJECT_TABLE);
        c.bus.write16(
            OBJECT_TABLE + 0x48,
            if seed & 1 == 0 { 8 } else { (-8i16) as u16 },
        );
        c.bus.write32(OBJECT_TABLE + 0x4c, SET_VISIBLE);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, TABLE);
        c.bus.write16(
            TABLE + PREVIOUS_STATE_SLOT,
            if seed & 1 == 0 { 8 } else { (-8i16) as u16 },
        );
        c.bus
            .write32(TABLE + PREVIOUS_STATE_SLOT + 4, PREVIOUS_STATE);
        c.bus.write32(RIDER + RIDER_VTABLE, RIDER_TABLE);
        c.bus.write16(
            RIDER_TABLE + RIDER_RESET_SLOT,
            if seed & 1 == 0 { 8 } else { (-8i16) as u16 },
        );
        c.bus
            .write32(RIDER_TABLE + RIDER_RESET_SLOT + 4, RESET_SLOTS);
        c.bus.write16(
            RIDER_TABLE + 0x40 + RIDER_RESET_SLOT,
            if seed & 1 == 0 { (-8i16) as u16 } else { 8 },
        );
        c.bus
            .write32(RIDER_TABLE + 0x40 + RIDER_RESET_SLOT + 4, RESET_SLOTS);
        c.bus.write32(WIDGET + WIDGET_DATA, 0x8123_4000 | seed);
        c.bus.write8(WIDGET + WIDGET_PAGE, (seed * 31) as u8);
        put_string(c, STRINGS, b"Rider");
        put_string(c, STRINGS + 0x40, b"Changed");
        c.g[A0][0] = wide(seed, STATE);
        c.g[A1][0] = wide(seed + 1, WIDGET);
        c.g[A2][0] = wide(seed + 2, 0x1357_0000 | seed);
        c.g[A3][0] = wide(seed, 0x2468_0000 | seed);
    }

    /// What the old bodies' real `sprintf` reads from the image: the C library state of its
    /// format parser and its formats (the typed side formats natively).
    fn formats(c: &mut Cpu) {
        difftest::c_library(c);
        difftest::put_c_str(c, 0x0045_f7d0, "kT_FULLBIO1%s");
        difftest::put_c_str(c, 0x004a_1670, "%s_s");
        difftest::put_c_str(c, 0x004a_1678, "DNA%d");
        difftest::put_c_str(c, 0x004a_1680, "FAVES%d");
        difftest::put_c_str(c, 0x004a_1688, "QNA%d");
    }

    // Missing/found scroll widgets, wide interface/name results and callback changes to
    // the screen/rider fields. The formatted bytes are consumed by the real call boundary.
    #[test]
    fn fill_bio_info_boundary() {
        fakes::boundary_mapped(
            new_bio,
            24,
            &|c, seed| {
                setup(c, seed, FILL_BIO);
                formats(c);
                let names: &[&[u8]] = &[b"", b"Rider", b"\x80\xff%A", b"First\0ignored"];
                put_string(c, STRINGS, names[(seed % 4) as usize]);
            },
            map_producers,
            &[],
        );
    }

    // Null widget; unknown, 6 and 9 messages; zero, pointer and high-word-only answers;
    // positive/negative this adjustments and an engine replaced by the virtual callback.
    #[test]
    fn on_widget_action_boundary() {
        fakes::boundary(on_widget_action_a, 48, &|c, seed| {
            setup(c, seed, 0x0019_12d0);
            c.g[A2][0] = [6, 9, 0, 0x1234_5678_0000_0006][(seed % 4) as usize];
            if seed % 7 == 0 {
                c.g[A1][0] = 0;
            }
        });
    }

    fn new_ctor(c: &mut Cpu) {
        rule_select_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Wide this/engine words; a base constructor overwriting derived fields; mask-byte
    // truncation and the derived writes visible before querying that mask.
    #[test]
    fn rule_select_ctor_boundary() {
        fakes::boundary(new_ctor, 24, &|c, seed| {
            setup(c, seed, 0x0019_1360);
            c.g[A1][0] = wide(seed + 1, ENGINE);
        });
    }

    // Both screen/list existence branches, all four labels, signed character bytes,
    // engine cached before hashing, live screen reads and a vtable replaced by lookup.
    #[test]
    fn init_boundary() {
        fakes::boundary(init_a, 24, &|c, seed| {
            setup(c, seed, 0x0019_08c0);
            // The screen, list and page-label names both sides hash.
            put_string(c, BIO_SCREEN_NAME, b"14rid_prof");
            put_string(c, BIO_LIST_NAME, b"ListBox0000");
            for (k, label) in PAGE_LABELS.into_iter().enumerate() {
                put_string(c, label, format!("kT_14Heading{}", k + 1).as_bytes());
            }
        });
    }

    // All four page dispatches and invalid negative/large pages. Each selected page
    // checks the complete ordered nine-object visibility journal and its fill call.
    #[test]
    fn show_page_boundary() {
        fakes::boundary(show_page_a, 28, &|c, seed| {
            setup(c, seed, SHOW_PAGE);
            let pages = [0, 1, 2, 3, 4, u32::MAX, 0x8000_0000];
            c.bus.write32(STATE + BIO_PAGE, pages[(seed % 7) as usize]);
        });
    }

    // Both visibility arms, all ten names and empty/missing/found screen walks.
    // Callbacks change selection, source bytes and the snapshotted picture table.
    #[test]
    fn show_rider_image_boundary() {
        fakes::boundary_mapped(
            new_image,
            40,
            &|c, seed| {
                setup(c, seed, SHOW_RIDER_IMAGE);
                formats(c);
                for index in 0..10 {
                    let name = STRINGS + 0x100 + index * 0x10;
                    let mut bytes = format!("Rider{index}").into_bytes();
                    match (seed + index) % 4 {
                        0 => bytes.clear(),
                        1 => bytes.extend_from_slice(b"\x80\xff%"),
                        2 => bytes.extend_from_slice(b"\0ignored"),
                        _ => {}
                    }
                    put_string(c, name, &bytes);
                    c.bus.write32(PICTURE_NAMES + 4 * index, name);
                }
                // Ghidra infers only param_1. This unused word survives to sprintf's
                // a3 save slot, but "%s_s" consumes only the a2 string argument.
                c.g[A3][0] = [0, u64::MAX, 0x8123_4567_7654_3210][(seed % 3) as usize];
            },
            map_producers,
            &[],
        );
    }

    fn setup_rows(c: &mut Cpu, seed: u32, entry: u32, table: u32, rows: u32) {
        setup(c, seed, entry);
        formats(c);
        for index in 0..10 * rows {
            let name = STRINGS + 0x100 + index * 12;
            put_string(c, name, format!("Text{index}").as_bytes());
            c.bus.write32(table + 4 * index, name);
        }
    }

    #[test]
    fn invalid_rider_page_guard() {
        let mut c = Cpu::detached();
        c.bus.write32(GATE, MAGIC);
        c.hooks.fatal = |c, entry, message| {
            assert_eq!(c.bus.read32(GATE), MAGIC);
            assert_eq!(message, "invalid rider biography table page");
            let calls = c.bus.read32(GUARD_CALLS);
            c.bus.write32(GUARD_CALLS, calls + 1);
            c.bus.write32(GUARD_ENTRY, entry);
        };
        for entry in [FILL_DNA, FILL_FAVES, FILL_QNA] {
            c.bus.write32(GUARD_CALLS, 0);
            c.bus.write32(STATE + BIO_RIDER, 9);
            assert_eq!(checked_rider_page(&mut c, STATE as u64, entry).unwrap(), 9);
            assert_eq!(c.bus.read32(GUARD_CALLS), 0);
            for rider in [10, 0x8000_0000, u32::MAX] {
                c.bus.write32(GUARD_CALLS, 0);
                c.bus.write32(STATE + BIO_RIDER, rider);
                assert!(checked_rider_page(&mut c, STATE as u64, entry).is_err());
                assert_eq!(c.bus.read32(GUARD_CALLS), 1);
                assert_eq!(c.bus.read32(GUARD_ENTRY), entry);
            }
        }
    }

    // Every row, all ten rider pages, missing/found widgets, live screen/page changes,
    // and source-table mutation after the Rust/old-stack snapshots have been taken.
    #[test]
    fn fill_dna_boundary() {
        fakes::boundary_mapped(
            new_dna,
            20,
            &|c, seed| {
                setup_rows(c, seed, FILL_DNA, DNA_NAMES, 8);
            },
            map_producers,
            &[],
        );
    }

    // All twelve labels, including two-digit row indices, all rider pages and
    // mixed absent/present objects with callback-driven page/screen changes.
    #[test]
    fn fill_faves_boundary() {
        fakes::boundary_mapped(
            new_faves,
            20,
            &|c, seed| {
                setup_rows(c, seed, FILL_FAVES, FAVES_NAMES, 12);
            },
            map_producers,
            &[],
        );
    }

    // All four Q&A rows, all ten rider pages, missing/found objects, snapshot
    // isolation and the same live-field mutation cases as the other table pages.
    #[test]
    fn fill_qna_boundary() {
        fakes::boundary_mapped(
            new_qna,
            20,
            &|c, seed| {
                setup_rows(c, seed, FILL_QNA, QNA_NAMES, 4);
            },
            map_producers,
            &[],
        );
    }
}

//! `bankmonitor_7` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-7`):
//! `BankMonitor_ctor`, `BankMonitor_BaseCtor` and `BankMonitor_InstallTickCallback`.
//!
//! The `BankMonitor`/`cMonitor` objects stay in guest RAM at their addresses and layouts, through
//! the named offsets below (vbase pointer at `+0`, counters, the 48 0x2c-byte timed callbacks at
//! `+0x98`, the vtable word at `+0x8d8`, the 64 0xc0-byte instances pointer at `+0x8ec`, and the
//! global `gMonitor` at `gp+0x688`). Calls to every other function stay `gcall`s by address so
//! the call logs match the generated bodies.
//!
//! The two constructors build a 0x20-byte vtable copy on a scratch frame of the old size
//! (`0x70` / `0x90`) at the old offset (`frame+0..frame+0x20`) and store the frame pointer into
//! the virtual base object's `+4`; the copied slot-1 delta is adjusted by the `this` offset
//! against the virtual base. This is the accepted stack-vtable-copy bridge (the typed code reads
//! the four quadwords from `.rodata` and fills the scratch frame itself).
//!
//! Held (not in `TYPED`), Rule 4:
//! - `PATH_TrackSubmitQueue` (0x3d41a8): its old frame's beat-position out-records are written by
//!   legacy callees (`PATH_TrackGetBeatPos` at `0x3d32b8` into `frame+0x20..0x38`, and nested
//!   inside `PATH_CalcNodeRepeatCount` at `0x3d3658` with `a2 = frame`, writing `frame+0..0x18`)
//!   and read back by the typed body (`frame+0x4`, `frame+0x10`, `frame+0x24`, `frame+0x30`) after
//!   the calls. The old body and its helpers stay in `crates/ssx3-game`.
//! - `SpeechBank_Load` (0x2af960): `sprintf` (0x417828) writes the 80-byte path into the old
//!   frame's scratch buffer (`frame+0`), which is then passed across calls to `BXFILE_exists`
//!   (0x317f38) and `FILE_load` (0x3e18c8). The old body stays in `crates/ssx3-game`.
//!
//! Floats: none computed here. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers (apart from the two vtable-copy scratch frames), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SOUND_MANAGER_CTOR: u32 = 0x002a_de88;
const SND_PLAY_PARAMS_CTOR: u32 = 0x002a_9350;
const BANK_MONITOR_TIMER_INIT: u32 = 0x002a_d848;
const BANK_MONITOR_BASE_CTOR: u32 = 0x002a_d9c8;
const BANK_MONITOR_INSTANCE_CTOR: u32 = 0x002a_b9e0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const SNDSYS_ADD_100HZ_CLIENT: u32 = 0x003b_5910;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The vtable blocks copied into the stack scratch frames (`.rodata`) and the object vtable
/// words written by the constructors.
const VT_MONITOR_SOUND_SYS: u32 = 0x0048_3bc0;
const VT_BANK_MONITOR: u32 = 0x0048_3b88;
const VT_MONITOR_BASE: u32 = 0x0048_3b48;
const VT_MONITOR: u32 = 0x0048_3ba8;
const STR_BANK_MONITOR_INSTANCE: u32 = 0x0048_3238;
const OPERATOR_NEW_SIZE: u32 = 0x3010;

/// `cMonitor` (`BankMonitor_BaseCtor`): the virtual base pointer (`+0`), counters (`+0x88`,
/// `+0x8c`, `+0x90`), the 48 timed callbacks (`+0x98`, 0x2c bytes each), the vtable word
/// (`+0x8d8`), and the embedded `cSoundSys` virtual base at `+0x8dc`.
const BASE_VBASE: u32 = 0x8dc;
const BASE_VTABLE: u32 = 0x8d8;
const BASE_COUNTER: u32 = 0x88;
const BASE_LAST_COUNTER: u32 = 0x8c;
const BASE_REENTRY: u32 = 0x90;
const BASE_SLOTS: u32 = 0x98;
const BASE_SLOT_SIZE: u32 = 0x2c;
const BASE_SLOT_COUNT: u32 = 48;

/// `cBankMonitor`: the virtual base pointer (`+0`), re-entry count (`+0x8dc`), Doppler and
/// positional enables (`+0x8e0`, `+0x8e4`), vtable word (`+0x8d8`), the instance array pointer
/// (`+0x8ec`), the 64-byte instance count header, and the embedded `cSoundSys` base at `+0x8f0`.
const BANK_VBASE: u32 = 0x8f0;
const BANK_REENTRY: u32 = 0x8dc;
const BANK_DOPPLER: u32 = 0x8e0;
const BANK_POSITIONAL: u32 = 0x8e4;
const BANK_INSTANCES: u32 = 0x8ec;
const BANK_INSTANCE_SIZE: u32 = 0xc0;
const BANK_INSTANCE_COUNT: u32 = 64;
const BANK_INSTANCE_COUNT_HEADER: u32 = 0x40;

/// The global `gMonitor` pointer at `gp+0x688`.
const G_MONITOR_GP: u32 = 0x688;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` when `f` succeeds (an
/// unwound callee leaves the frame lowered, as the old body does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(frame);
    let result = f(c, frame);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// The not-in-charge stack vtable copy shared by both constructors: copy four quadwords from
/// `source` into the scratch `frame`, point the object's vtable at it, and fix up the copied
/// slot-1 delta (`lhu(source + 8)`) with the `this` offset from the virtual base.
fn copy_vtable_to_stack(c: &mut Cpu, this: u32, frame: u32, source: u32, vbase_offset: u32) {
    let w0 = c.ld(source);
    let w1 = c.ld(source.wrapping_add(8));
    let w2 = c.ld(source.wrapping_add(0x10));
    let w3 = c.ld(source.wrapping_add(0x18));
    let obj = rd32(c, this);
    c.sd(frame.wrapping_add(8), w1);
    c.sd(frame.wrapping_add(0x10), w2);
    c.sd(frame, w0);
    c.sd(frame.wrapping_add(0x18), w3);
    wr32(c, obj.wrapping_add(4), frame);
    let delta_slot = c.lhu(source.wrapping_add(8)) as u32;
    let obj = rd32(c, this);
    let base = obj.wrapping_sub(vbase_offset);
    let adjustment = this.wrapping_sub(base);
    let adjusted = delta_slot.wrapping_add(adjustment);
    c.sh(frame.wrapping_add(8), adjusted as u64);
}

// --- Constructors and tick callback. -----------------------------------------------------------

/// `cMonitor* cMonitor_cMonitor(cMonitor* self, int inchrg, int heap)` (0x2ad9c8): when `inchrg`
/// is nonzero, store the embedded virtual base pointer (`self + 0x8dc`) and construct the sound
/// manager reference (`SoundManagerRef_ctor`); construct the play params (`SndPlayParams_ctor`,
/// `(self, 0, heap)`); write the sound-sys vtable word into the virtual base (`+4`), or for a
/// derived (not-in-charge) construction put the adjusted stack copy there; clear the counters,
/// write the monitor vtable, initialise the 48 0x2c-byte timed callbacks and record `gMonitor`;
/// returns `self`.
pub fn bank_monitor_base_ctor(c: &mut Cpu, this: u32, inchrg: u64, heap: u32) -> R<u32> {
    with_stack(c, 0x70, |c, frame| -> R<u32> {
        if inchrg != 0 {
            let vbase = this.wrapping_add(BASE_VBASE);
            wr32(c, this, vbase);
            gcall(c, SOUND_MANAGER_CTOR, [vbase, heap, heap])?;
        }
        gcall(c, SND_PLAY_PARAMS_CTOR, [this, 0, heap])?;
        let obj = rd32(c, this);
        wr32(c, obj.wrapping_add(4), VT_MONITOR_SOUND_SYS);
        if inchrg == 0 {
            copy_vtable_to_stack(c, this, frame, VT_MONITOR_SOUND_SYS, BASE_VBASE);
        }
        wr32(c, this.wrapping_add(BASE_COUNTER), 0);
        wr32(c, this.wrapping_add(BASE_LAST_COUNTER), 0);
        wr32(c, this.wrapping_add(BASE_VTABLE), VT_MONITOR);
        wr32(c, this.wrapping_add(BASE_REENTRY), 0);
        let mut slot = this.wrapping_add(BASE_SLOTS);
        for i in 0..BASE_SLOT_COUNT {
            gcall(c, BANK_MONITOR_TIMER_INIT, [slot])?;
            slot = slot.wrapping_add(BASE_SLOT_SIZE);
            if i + 1 < BASE_SLOT_COUNT && event_due(c) {
                deliver_event_here(c, 0x002a_da90);
            }
        }
        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(G_MONITOR_GP), this);
        Ok(this)
    })
}

/// `cBankMonitor* cBankMonitor_cBankMonitor(int audioMode)` actually
/// `(cBankMonitor* self, int inchrg, int heap)` (0x2acd08): when `inchrg` is nonzero, store the
/// embedded virtual base pointer (`self + 0x8f0`) and construct the sound manager reference;
/// call `BankMonitor_BaseCtor(self, 0, heap)`; write the bank-monitor vtable word into the
/// virtual base (`+4`) (or the adjusted stack copy for a derived construction); clear the
/// re-entry count, set the Doppler/positional enables and the monitor vtable; allocate the
/// 64-instance array (`operator_new_named(0x3010, "BankMonitorInstance")`), store its 0x40
/// count header, construct all 64 0xc0-byte instances and store the array pointer (`+0x10` of
/// the allocation) at `self + 0x8ec`; returns `self`.
pub fn bank_monitor_ctor(c: &mut Cpu, this: u32, inchrg: u64, heap: u32) -> R<u32> {
    with_stack(c, 0x90, |c, frame| -> R<u32> {
        if inchrg != 0 {
            let vbase = this.wrapping_add(BANK_VBASE);
            wr32(c, this, vbase);
            gcall(c, SOUND_MANAGER_CTOR, [vbase, heap, heap])?;
        }
        gcall(c, BANK_MONITOR_BASE_CTOR, [this, 0, heap])?;
        let obj = rd32(c, this);
        wr32(c, obj.wrapping_add(4), VT_BANK_MONITOR);
        if inchrg == 0 {
            copy_vtable_to_stack(c, this, frame, VT_BANK_MONITOR, BANK_VBASE);
        }
        wr32(c, this.wrapping_add(BANK_REENTRY), 0);
        wr32(c, this.wrapping_add(BANK_POSITIONAL), 1);
        wr32(c, this.wrapping_add(BANK_DOPPLER), 1);
        wr32(c, this.wrapping_add(BASE_VTABLE), VT_MONITOR_BASE);
        let alloc = gcall(
            c,
            OPERATOR_NEW_NAMED,
            [OPERATOR_NEW_SIZE, STR_BANK_MONITOR_INSTANCE],
        )?;
        wr32(c, alloc, BANK_INSTANCE_COUNT_HEADER);
        let base = alloc.wrapping_add(0x10);
        let mut slot = base;
        for i in 0..BANK_INSTANCE_COUNT {
            gcall(c, BANK_MONITOR_INSTANCE_CTOR, [slot])?;
            slot = slot.wrapping_add(BANK_INSTANCE_SIZE);
            if i + 1 < BANK_INSTANCE_COUNT && event_due(c) {
                deliver_event_here(c, 0x002a_ce00);
            }
        }
        wr32(c, this.wrapping_add(BANK_INSTANCES), base);
        Ok(this)
    })
}

/// `void cMonitor::MONITOR_BeginMonitoring()` (0x2adbf0): register `cMonitor_Tick100Hz`
/// (`0x2ad998`) with the sound system's 100 Hz client list (`SNDSYS_add100hzclient`).
pub fn bank_monitor_install_tick_callback(c: &mut Cpu) -> R<()> {
    let _ = gcall(c, SNDSYS_ADD_100HZ_CLIENT, [0x002a_d998])?;
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bank_monitor_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_ctor(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_bank_monitor_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_base_ctor(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_bank_monitor_install_tick_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_install_tick_callback(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_cd08, a_bank_monitor_ctor, "BankMonitor_ctor"),
    (
        0x002a_d9c8,
        a_bank_monitor_base_ctor,
        "BankMonitor_BaseCtor",
    ),
    (
        0x002a_dbf0,
        a_bank_monitor_install_tick_callback,
        "BankMonitor_InstallTickCallback",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `bankmonitor_7`).
    const GATE: u32 = DATA + 0x21f0;
    const MAGIC: u32 = 0x5e20_0010;

    // Fixture controls, results and objects: DATA + 0x10000 .. 0x14000.
    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_COUNT: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const OBJ: u32 = FIX + 0x1000;
    const VBASE: u32 = FIX + 0x2000;
    const NEWBUF: u32 = FIX + 0x3000;

    // The actual `.rodata` vtable words the two not-in-charge stack copies read.
    const VT_MONITOR_SOUND_SYS_WORDS: [u32; 8] = [
        0x0000_f724,
        0,
        0x0000_f724,
        0x002a_dac8,
        0,
        0x002a_df80,
        0,
        0,
    ];
    const VT_BANK_MONITOR_WORDS: [u32; 8] = [
        0x0000_f710,
        0,
        0x0000_f710,
        0x002a_ce40,
        0,
        0x002a_df80,
        0,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fill_bytes(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(at.wrapping_add(i), r.next_u32());
        }
    }

    fn write_words(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            put32(c, at.wrapping_add(4 * i as u32), *w);
        }
    }

    fn respond(c: &mut Cpu, answer: u32) {
        c.g[V0][0] = sx(answer);
        let n = c.bus.read32(CFG_COUNT);
        c.bus.write32(CFG_COUNT, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                use std::ptr::addr_of_mut;
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_sound_manager_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0000 ^ n)
        };
        fake_snd_play_params_ctor s08 OVERRIDE_002A9350 f_002a9350__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0100 ^ n)
        };
        fake_timer_init s08 OVERRIDE_002AD848 f_002ad848__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0200 ^ n)
        };
        fake_base_ctor s08 OVERRIDE_002AD9C8 f_002ad9c8__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0300 ^ n)
        };
        fake_instance_ctor s08 OVERRIDE_002AB9E0 f_002ab9e0__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0400 ^ n)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| respond(c, NEWBUF);
        fake_snd_add_tick s13 OVERRIDE_003B5910 f_003b5910__generated |c| {
            let n = c.bus.read32(CFG_COUNT);
            respond(c, 0x2000_0500 ^ n)
        };
    }

    fn common_fixture(c: &mut Cpu, seed: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.bus.write32(CFG_COUNT, 0);
        c.bus.write32(CFG_UNWIND, u32::MAX);
        c.bus.write64(RESULT, 0);
        write_words(c, VT_MONITOR_SOUND_SYS, &VT_MONITOR_SOUND_SYS_WORDS);
        write_words(c, VT_BANK_MONITOR, &VT_BANK_MONITOR_WORDS);
        r
    }

    // Old/typed wrappers journal the returned v0 into RESULT (the boundary compares RAM).
    fn old_base_ctor(c: &mut Cpu) {
        ssx3_ee::s08::f_002ad9c8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_base_ctor(c: &mut Cpu) {
        a_bank_monitor_base_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s08::f_002acd08__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ctor(c: &mut Cpu) {
        a_bank_monitor_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_install_tick(c: &mut Cpu) {
        ssx3_ee::s08::f_002adbf0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_install_tick(c: &mut Cpu) {
        a_bank_monitor_install_tick_callback(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// The three `inchrg` forms: false, true, and high-word-only (whole-register nonzero check).
    fn inchrg_of(seed: u32, r: &mut Rng) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff,
            4 => (r.next_u32() as u64) | 1,
            _ => 0,
        }
    }

    // --- BankMonitor_BaseCtor. -----------------------------------------------------------------
    // Branches: inchrg == 0 (stack vtable copy path) / nonzero with high word only / normal;
    // SoundManagerRef_ctor called only when in charge; SndPlayParams_ctor always; vtable store
    // before the stack copy; all 48 timer initialisations; unwind in SoundManagerRef_ctor,
    // SndPlayParams_ctor, early/middle/last timer init (normal return otherwise); heap zero and
    // nonzero. The loop's event-due back edge is not reached (native body charges no cycles).
    #[test]
    fn bank_monitor_base_ctor_boundary() {
        fakes::boundary(old_base_ctor, new_base_ctor, 128, &|c, seed| {
            let mut r = common_fixture(c, seed, 0x002a_d9c8);
            fill_bytes(c, &mut r, OBJ, 0x900);
            fill_bytes(c, &mut r, VBASE, 0x40);
            put32(c, OBJ, VBASE);
            let inchrg = inchrg_of(seed, &mut r);
            let heap = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            let in_charge = inchrg != 0;
            let last_timer = if in_charge { 49 } else { 48 };
            let unwind = match (seed / 6) % 8 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 10,
                5 => last_timer,
                6 => 3,
                _ => 47,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = inchrg;
            c.g[A2][0] = sx(heap);
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_d9c8;
        });
    }

    // --- BankMonitor_ctor. ---------------------------------------------------------------------
    // Branches: inchrg == 0 (stack vtable copy path) / nonzero with high word only / normal;
    // SoundManagerRef_ctor called only when in charge; BankMonitor_BaseCtor always; vtable store
    // and stack copy; operator_new_named allocation and its 0x40 header; all 64 instance
    // constructors with 0xc0 stride; unwind in SoundManagerRef_ctor, BaseCtor, operator_new_named,
    // early/middle/last instance ctor (normal return otherwise); heap zero and nonzero. The
    // loop's event-due back edge is not reached (native body charges no cycles).
    #[test]
    fn bank_monitor_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 128, &|c, seed| {
            let mut r = common_fixture(c, seed, 0x002a_cd08);
            fill_bytes(c, &mut r, OBJ, 0x900);
            fill_bytes(c, &mut r, VBASE, 0x40);
            put32(c, OBJ, VBASE);
            let inchrg = inchrg_of(seed, &mut r);
            let heap = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            let in_charge = inchrg != 0;
            let first_inst = if in_charge { 3 } else { 2 };
            let last_inst = if in_charge { 66 } else { 65 };
            let unwind = match (seed / 6) % 8 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => first_inst + 10,
                5 => last_inst,
                6 => first_inst,
                _ => first_inst + 32,
            };
            c.bus.write32(CFG_UNWIND, unwind);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = inchrg;
            c.g[A2][0] = sx(heap);
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_cd08;
        });
    }

    // --- BankMonitor_InstallTickCallback. ------------------------------------------------------
    // Branches: callee returns normally; callee unwinds (propagated). The argument is always the
    // tick callback 0x2ad998.
    #[test]
    fn bank_monitor_install_tick_callback_boundary() {
        fakes::boundary(old_install_tick, new_install_tick, 48, &|c, seed| {
            common_fixture(c, seed, 0x002a_dbf0);
            c.bus
                .write32(CFG_UNWIND, if seed % 3 == 0 { 0 } else { u32::MAX });
            c.g[RA][0] = sx(0x0012_3450);
            c.pc = 0x002a_dbf0;
        });
    }
}

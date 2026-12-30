//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-1`): the trigger manager unload and global empty call, the
//! trigger-stack constructor, and the stack push/pop (`recordEnter` / `recordExitGetNext`).
//!
//! The manager and its trigger stacks stay in guest RAM where the register-level code still
//! reads them, through named offsets. Calls into code that is still register-level (the active
//! list clear, the trigger-stack clear, the trigger purge and clear, the chase controller reset
//! and the empty stub) stay `gcall`s / whole-register calls by address, so the call logs match
//! the old bodies'.
//!
//! Whole 64-bit lanes: the constructor's returned object pointer, the unload's manager argument
//! at its two manager calls, the empty call's forwarded manager argument and the pop's stack key
//! are whole 64-bit registers in the old bodies, and are kept whole here.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the pop loop, stack frames and
//! callee-saved spills, and the stale argument registers the old bodies leave in calls that do
//! not read them. Kernel services: none.

/// `ActiveCameraTriggerList_Clear(list)` (`cActiveTriggerList::purge`).
#[cfg(test)]
const ACTIVE_TRIGGER_LIST_CLEAR: u32 = 0x0016_c628;
use crate::abi::{ret, set_reg, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `CameraTriggerStack_Clear(stack)` (`cCameraTriggerStack::init`).
const TRIGGER_STACK_CLEAR: u32 = 0x0016_d200;
/// `CameraTriggerMan_RemoveAllTriggers(man)` (`cCameraTriggerMan::purge`).
const REMOVE_ALL_TRIGGERS: u32 = 0x0016_cbe0;
/// `CameraTriggerMan_ClearData(man)` (`cCameraTriggerList::init`).
const CLEAR_DATA: u32 = 0x0016_bf20;
/// `Camera_resetChaseControllerSwitches()` (also `GameCamera_ResetAllChaseControllers`).
const RESET_CHASE_CONTROLLER_SWITCHES: u32 = 0x0015_dc18;
/// `CameraTriggerMan_EmptyStub(global, man)`.
const EMPTY_STUB: u32 = 0x0016_cf40;

// --- Guest data. ----------------------------------------------------------------------------

/// `gCamTriggerMan` (`D_004C5830`).
const G_CAM_TRIGGER_MAN: u32 = 0x004c_5830;

// `cCameraTriggerMan`: two active trigger lists and two trigger stacks.
const ACTIVE_TRIGGER_LIST: u32 = 0x14;
const ACTIVE_TRIGGER_LIST_1: u32 = 0x18;
const CAMERA_TRIGGER_STACK: u32 = 0x1c;
const CAMERA_TRIGGER_STACK_1: u32 = 0x3c;

// `cCameraTriggerStack`.
const STACK_NUM_TRIGGERS: u32 = 0x0;
const STACK_LAST_ENTER_PLAYED: u32 = 0x4;
const STACK_TRIGGER_IDS: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target(a0..a3)` with whole 64-bit lanes (the old bodies copy whole registers); the
/// callee's result stays in `v0`.
fn call_regs(c: &mut Cpu, target: u32, args: [u64; 4]) -> R<()> {
    icall(c, target, &Args::whole(&args))?;
    Ok(())
}

// --- CameraTriggerMan_Unload (0x16c9b0). ----------------------------------------------------

/// `void CameraTriggerMan_Unload(CameraTriggerMan* man)` (0x16c9b0): clear both active trigger
/// lists, clear both trigger stacks, remove every trigger, clear the trigger list data and reset
/// the chase controller switches. The manager is passed whole to the two manager calls; the
/// list/stack pointers are its low word plus the member offsets.
pub fn camera_trigger_man_unload(c: &mut Cpu, man: u64) -> R<()> {
    let m = man as u32;
    crate::triggeralgorithms::call_active_camera_trigger_list_clear(
        c,
        m.wrapping_add(ACTIVE_TRIGGER_LIST),
    )?;
    crate::triggeralgorithms::call_active_camera_trigger_list_clear(
        c,
        m.wrapping_add(ACTIVE_TRIGGER_LIST_1),
    )?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(CAMERA_TRIGGER_STACK),
    )?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(CAMERA_TRIGGER_STACK_1),
    )?;
    call_regs(c, REMOVE_ALL_TRIGGERS, [man, 0, 0, 0])?;
    call_regs(c, CLEAR_DATA, [man, 0, 0, 0])?;
    gcall(c, RESET_CHASE_CONTROLLER_SWITCHES, NO_ARGS)?;
    Ok(())
}

// --- CameraTriggerMan_EmptyGlobalCall (0x16cf18). -------------------------------------------

/// `void CameraTriggerMan_EmptyGlobalCall(void* man)` (0x16cf18): call
/// `CameraTriggerMan_EmptyStub(&gCamTriggerMan, man)` with the manager argument as a whole
/// 64-bit register.
pub fn camera_trigger_man_empty_global_call(c: &mut Cpu, man: u64) -> R<()> {
    call_regs(c, EMPTY_STUB, [G_CAM_TRIGGER_MAN as u64, man, 0, 0])
}

// --- CameraTriggerStack_ctor (0x16d210). ----------------------------------------------------

/// `cCameraTriggerStack* CameraTriggerStack_ctor(cCameraTriggerStack* self)` (0x16d210): clear
/// the stack and return it (the whole 64-bit pointer).
pub fn camera_trigger_stack_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call_regs(c, TRIGGER_STACK_CLEAR, [this, 0, 0, 0])?;
    Ok(this)
}

// --- CameraTriggerMan_PushTriggerStack (0x16d238). ------------------------------------------

/// `void CameraTriggerMan_PushTriggerStack(CameraTriggerStack* stack, int id)` (0x16d238):
/// write the id at `items[count]` and `LastEnterPlayed`, increment the count. Leaves the new
/// count sign-extended in `v0`.
pub fn camera_trigger_man_push_trigger_stack(c: &mut Cpu, stack: u32, value: u32) -> u32 {
    let count = rd32(c, stack.wrapping_add(STACK_NUM_TRIGGERS));
    let slot = stack.wrapping_add(count << 2);
    wr32(c, slot.wrapping_add(STACK_TRIGGER_IDS), value);
    wr32(c, stack.wrapping_add(STACK_LAST_ENTER_PLAYED), value);
    let next = rd32(c, stack.wrapping_add(STACK_NUM_TRIGGERS)).wrapping_add(1);
    wr32(c, stack.wrapping_add(STACK_NUM_TRIGGERS), next);
    next
}

// --- CameraTriggerMan_PopTriggerStack (0x16d260). -------------------------------------------

/// `int CameraTriggerMan_PopTriggerStack(CameraTriggerStack* stack, int key, int* changed,
/// int* out)` (0x16d260): remove the first item whose sign-extended word equals the whole
/// 64-bit key, shifting the later items down and decrementing the count; then compare the new
/// top with `LastEnterPlayed`. Returns 1 when the stack is empty after the removal (and writes
/// `*changed = 0`), else 0 with `*changed = 1` and `*out = new top` when it differs.
pub fn camera_trigger_man_pop_trigger_stack(
    c: &mut Cpu,
    stack: u32,
    key: u64,
    changed: u32,
    out: u32,
) -> u32 {
    let count_addr = stack.wrapping_add(STACK_NUM_TRIGGERS);
    let top_addr = stack.wrapping_add(STACK_LAST_ENTER_PLAYED);
    let ids = stack.wrapping_add(STACK_TRIGGER_IDS);

    let mut count = c.lw(count_addr);
    if count != 0 {
        let mut index = 0u32;
        let mut entry = ids;
        loop {
            if c.lw(entry) != key {
                count = c.lw(count_addr);
            } else {
                let mut j = index.wrapping_add(1);
                if sx(j) < count {
                    let mut src = ids.wrapping_add(j << 2);
                    loop {
                        let item = c.lw(src);
                        j = j.wrapping_add(1);
                        c.sw(src.wrapping_sub(4), item);
                        let total = c.lw(count_addr);
                        let more = sx(j) < total;
                        src = src.wrapping_add(4);
                        if !more {
                            break;
                        }
                    }
                }
                let reduced = (c.lw(count_addr) as u32).wrapping_sub(1);
                wr32(c, count_addr, reduced);
                break;
            }
            index = index.wrapping_add(1);
            let more = sx(index) < count;
            entry = entry.wrapping_add(4);
            if !more {
                break;
            }
        }
    }

    let count = c.lw(count_addr);
    let slot = ((count as u32).wrapping_sub(1)) << 2;
    if count == 0 {
        wr32(c, changed, 0);
        return 1;
    }
    let top = c.lw(top_addr);
    let item = c.lw(stack.wrapping_add(slot).wrapping_add(STACK_TRIGGER_IDS));
    if item != top {
        wr32(c, changed, 1);
        wr32(c, out, item as u32);
    } else {
        wr32(c, changed, 0);
    }
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_trigger_man_unload(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_unload)
}

fn e_camera_trigger_man_unload(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_unload(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_empty_global_call(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_empty_global_call)
}

fn e_camera_trigger_man_empty_global_call(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_empty_global_call(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_stack_ctor(c: &mut Cpu) {
    adapt(c, e_camera_trigger_stack_ctor)
}

fn e_camera_trigger_stack_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(camera_trigger_stack_ctor(c, a.d(0))?))
}

fn a_camera_trigger_man_push_trigger_stack(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_push_trigger_stack)
}

fn e_camera_trigger_man_push_trigger_stack(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_man_push_trigger_stack(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_camera_trigger_man_pop_trigger_stack(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_pop_trigger_stack)
}

fn e_camera_trigger_man_pop_trigger_stack(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_man_pop_trigger_stack(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
        a.w(3),
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTriggerMan_PushTriggerStack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_push_trigger_stack(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016d238;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_push_trigger_stack)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = camera_trigger_man_push_trigger_stack(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_PopTriggerStack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_pop_trigger_stack(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016d260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_pop_trigger_stack)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = camera_trigger_man_pop_trigger_stack(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, x3);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_Unload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_unload(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c9b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_unload)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_trigger_man_unload(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerStack_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_stack_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016d210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_stack_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_trigger_stack_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_c9b0,
        a_camera_trigger_man_unload,
        "CameraTriggerMan_Unload",
    ),
    (
        0x0016_cf18,
        a_camera_trigger_man_empty_global_call,
        "CameraTriggerMan_EmptyGlobalCall",
    ),
    (
        0x0016_d210,
        a_camera_trigger_stack_ctor,
        "CameraTriggerStack_ctor",
    ),
    (
        0x0016_d238,
        a_camera_trigger_man_push_trigger_stack,
        "CameraTriggerMan_PushTriggerStack",
    ),
    (
        0x0016_d260,
        a_camera_trigger_man_pop_trigger_stack,
        "CameraTriggerMan_PopTriggerStack",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman`).
    const GATE: u32 = DATA + 0x4870;
    const MAGIC: u32 = 0x5e32_0018;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const CTRL_UNWIND: u32 = FIX + 0x3f000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_raw(c: &mut Cpu, a: usize, v: u64) {
        c.g[a][0] = v;
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    store_v0!(unload_typed, a_camera_trigger_man_unload);
    store_v0!(empty_typed, a_camera_trigger_man_empty_global_call);
    store_v0!(ctor_typed, a_camera_trigger_stack_ctor);
    store_v0!(push_typed, a_camera_trigger_man_push_trigger_stack);
    store_v0!(pop_typed, a_camera_trigger_man_pop_trigger_stack);

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake that unwinds at the call whose target is in `CTRL_UNWIND`: it leaves `v` in `v0`
    /// and a wrong `pc`, as a host-thread unwind does.
    fn maybe_unwind(c: &mut Cpu, target: u32, v: u32) -> bool {
        if c.bus.read32(CTRL_UNWIND) == target {
            c.g[V0][0] = sx(v);
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_active_list_clear s02 OVERRIDE_0016C628 f_0016c628__generated |c| {
            if maybe_unwind(c, ACTIVE_TRIGGER_LIST_CLEAR, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_stack_clear s02 OVERRIDE_0016D200 f_0016d200__generated |c| {
            if maybe_unwind(c, TRIGGER_STACK_CLEAR, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_remove_all s02 OVERRIDE_0016CBE0 f_0016cbe0__generated |c| {
            if maybe_unwind(c, REMOVE_ALL_TRIGGERS, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_clear_data s02 OVERRIDE_0016BF20 f_0016bf20__generated |c| {
            if maybe_unwind(c, CLEAR_DATA, 0) {
                return;
            }
            answer(c, 0);
        };
        fake_reset_chase s01 OVERRIDE_0015DC18 f_0015dc18__generated |c| {
            if maybe_unwind(c, RESET_CHASE_CONTROLLER_SWITCHES, 0x1234) {
                return;
            }
            answer(c, 0x1234_5678);
        };
        fake_empty_stub s02 OVERRIDE_0016CF40 f_0016cf40__generated |c| {
            if maybe_unwind(c, EMPTY_STUB, 0x55) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes gated on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraTriggerMan_Unload. --------------------------------------------------------------

    /// Reached: both active-list clears, both stack clears, the manager purge and clear, the
    /// chase reset, canonical and noncanonical manager high words, and unwind at every distinct
    /// target (active-list clear, stack clear, remove-all, clear-data, chase reset). Not
    /// reached: none.
    #[test]
    fn camera_trigger_man_unload_boundary() {
        const MAN: u32 = FIX + 0x1000;
        run(unload_typed, 0x0016_c9b0, SEEDS, &|c, r, seed| {
            fill(c, r, MAN, 0x20);
            let high = if seed % 3 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            put_raw(c, A0, high | MAN as u64);
            put32(
                c,
                CTRL_UNWIND,
                match seed % 8 {
                    0 => ACTIVE_TRIGGER_LIST_CLEAR,
                    1 => TRIGGER_STACK_CLEAR,
                    2 => REMOVE_ALL_TRIGGERS,
                    3 => CLEAR_DATA,
                    4 => RESET_CHASE_CONTROLLER_SWITCHES,
                    _ => 0,
                },
            );
        });
    }

    // --- CameraTriggerMan_EmptyGlobalCall. ----------------------------------------------------

    /// Reached: the stub call with `a0 = D_004C5830` and the whole 64-bit manager in `a1`, with
    /// canonical and noncanonical manager high words, `v0` left untouched, and unwind at the
    /// stub. Not reached: none.
    #[test]
    fn camera_trigger_man_empty_global_call_boundary() {
        const SELF: u32 = FIX + 0x3000;
        run(empty_typed, 0x0016_cf18, SEEDS, &|c, r, seed| {
            let high = if seed % 3 == 0 {
                0
            } else {
                (r.next_u32() as u64) << 32
            };
            put_raw(c, A0, high | SELF as u64);
            put_raw(c, V0, ((r.next_u32() as u64) << 32) | r.next_u32() as u64);
            put32(c, CTRL_UNWIND, if seed % 16 == 15 { EMPTY_STUB } else { 0 });
        });
    }

    // --- CameraTriggerStack_ctor. --------------------------------------------------------------

    /// Reached: the stack clear call with the whole 64-bit object pointer forwarded in `a0`,
    /// the pointer returned whole (canonical and noncanonical high words), and unwind at the
    /// clear. Not reached: none.
    #[test]
    fn camera_trigger_stack_ctor_boundary() {
        const STACK_OBJ: u32 = FIX + 0x2000;
        run(ctor_typed, 0x0016_d210, SEEDS, &|c, r, seed| {
            fill(c, r, STACK_OBJ, 8);
            let high = if seed % 4 == 0 {
                0
            } else {
                (r.next_u32() as u64) << 32
            };
            put_raw(c, A0, high | STACK_OBJ as u64);
            put32(
                c,
                CTRL_UNWIND,
                if seed % 8 == 7 {
                    TRIGGER_STACK_CLEAR
                } else {
                    0
                },
            );
        });
    }

    // --- CameraTriggerMan_PushTriggerStack. ----------------------------------------------------

    /// Reached: counts 0, 1, 5, 6, wrapping low-word shifts `0x40000000`/`0x40000001`,
    /// negative counts `0xfffffffd`/`0xffffffff`, and `0x7fffffff`; whole-register value with
    /// high bits stored as its low word; noncanonical stack high word; returned count
    /// sign-extended. Leaf, no branches. Not reached: none.
    #[test]
    fn camera_trigger_man_push_trigger_stack_boundary() {
        const STACK: u32 = FIX + 0x2000;
        run(push_typed, 0x0016_d238, SEEDS, &|c, r, seed| {
            fill(c, r, STACK.wrapping_sub(0x40), 0x80);
            let counts = [
                0u32,
                1,
                5,
                6,
                0x4000_0000,
                0x4000_0001,
                0xffff_fffd,
                0xffff_ffff,
                0x7fff_ffff,
            ];
            let count = counts[(seed as usize) % counts.len()];
            put32(c, STACK.wrapping_add(STACK_NUM_TRIGGERS), count);
            let high = if seed % 2 == 0 {
                0
            } else {
                (r.next_u32() as u64) << 32
            };
            put_raw(c, A0, high | STACK as u64);
            put_raw(c, A1, ((r.next_u32() as u64) << 32) | r.next_u32() as u64);
        });
    }

    // --- CameraTriggerMan_PopTriggerStack. -----------------------------------------------------

    /// Reached: empty stack; one-item match emptying the stack; match at index 0, middle and
    /// last with the shift loop running and skipped; not-found key; low-word-only key with a
    /// noncanonical high word; negative item word matched sign-extended and missed by a
    /// zero-extended key; duplicate keys; `item == top` and `item != top`; changed/out pointing
    /// inside the stack; noncanonical stack high word. Leaf. Not reached: none.
    #[test]
    fn camera_trigger_man_pop_trigger_stack_boundary() {
        const STACK: u32 = FIX + 0x2000;
        const CHANGED: u32 = FIX + 0x100;
        const OUT: u32 = FIX + 0x200;
        run(pop_typed, 0x0016_d260, SEEDS, &|c, r, seed| {
            fill(c, r, STACK, 0x20);
            fill(c, r, CHANGED, 8);
            fill(c, r, OUT, 8);
            let (count, items, key, alias): (u32, [u32; 5], u64, bool) = match seed % 12 {
                0 => (0, [0; 5], 7, false),
                1 => (1, [17, 0, 0, 0, 0], 17, false),
                2 => (3, [5, 6, 7, 0, 0], 5, false),
                3 => (3, [5, 6, 7, 0, 0], 6, false),
                4 => (3, [5, 6, 7, 0, 0], 7, false),
                5 => (3, [5, 6, 7, 0, 0], 99, false),
                6 => (2, [5, 6, 0, 0, 0], 0x1_0000_0005, false),
                7 => (
                    2,
                    [0xffff_fffe, 0xffff_fffd, 0, 0, 0],
                    0xffff_ffff_ffff_fffe,
                    false,
                ),
                8 => (
                    2,
                    [0xffff_fffe, 0xffff_fffd, 0, 0, 0],
                    0x0000_0000_ffff_fffe,
                    false,
                ),
                9 => (5, [1, 2, 3, 4, 5], 3, false),
                10 => (4, [9, 9, 9, 9, 0], 9, false),
                _ => (3, [5, 6, 7, 0, 0], 6, true),
            };
            let top_word = if count > 0 {
                let last = items[(count - 1) as usize];
                if (seed / 12) % 2 == 0 {
                    last
                } else {
                    last.wrapping_add(0x100)
                }
            } else {
                r.next_u32()
            };
            put32(c, STACK.wrapping_add(STACK_NUM_TRIGGERS), count);
            put32(c, STACK.wrapping_add(STACK_LAST_ENTER_PLAYED), top_word);
            for i in 0..5u32 {
                put32(
                    c,
                    STACK.wrapping_add(STACK_TRIGGER_IDS).wrapping_add(4 * i),
                    items[i as usize],
                );
            }
            let (changed, out) = if alias {
                (
                    STACK.wrapping_add(STACK_LAST_ENTER_PLAYED),
                    STACK.wrapping_add(STACK_TRIGGER_IDS),
                )
            } else {
                (CHANGED, OUT)
            };
            let high = if seed % 5 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            put_raw(c, A0, high | STACK as u64);
            put_raw(c, A1, key);
            put_raw(c, A2, sx(changed));
            put_raw(c, A3, sx(out));
        });
    }
}

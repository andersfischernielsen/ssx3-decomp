//! `src/camera/trigger/cameratriggervolumes.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggervolumes-1`): the active camera trigger list constructor and
//! destructor, and the camera trigger destructor.
//!
//! The active list stays in guest RAM where the register-level code still reads it, through its
//! named head word (`+0x0`): the constructor clears it, and the destructor purges it through
//! `ActiveCameraTriggerList_Clear` (0x16c628) and then frees the list with `__builtin_delete`
//! (0x317e50) when the flags word has bit 0 set. Both callees are still register-level and stay
//! `gcall`s by address so the call logs match the old bodies'. `CameraTrigger_dtor` is the same
//! flag-gated `__builtin_delete(this)` with no vtable store.
//!
//! The constructor returns `self` whole (all 64 bits), as the old body moves its incoming `a0`
//! register into `v0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved spills, and the stale
//! argument registers the old bodies leave for callees that do not read them. Kernel services:
//! none.

/// `__builtin_delete(ptr)` (`operator_delete`).
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `ActiveCameraTriggerList_Clear(list)` (`cActiveTriggerList::purge`).
#[cfg(test)]
const ACTIVE_CAMERA_TRIGGER_LIST_CLEAR: u32 = 0x0016_c628;
use crate::abi::{ret, set_reg};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// The active trigger list's head pointer word (`cActiveTriggerList::m_head`).
const LIST_HEAD: u32 = 0x0;

// --- Helpers. ----------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- ActiveCameraTriggerList_ctor (0x16c5d0). -------------------------------------------------

/// `ActiveCameraTriggerList* ActiveCameraTriggerList_ctor(ActiveCameraTriggerList* self)`
/// (0x16c5d0): clear the head word at `self` and return `self` (the whole 64-bit pointer).
pub fn active_camera_trigger_list_ctor(c: &mut Cpu, this: u64) -> u64 {
    wr32(c, (this as u32).wrapping_add(LIST_HEAD), 0);
    this
}

// --- ActiveCameraTriggerList_dtor (0x16c5e0). -------------------------------------------------

/// `void ActiveCameraTriggerList_dtor(ActiveCameraTriggerList* list, uint flags)` (0x16c5e0):
/// purge the list, then free it with `__builtin_delete` when `flags & 1`.
pub fn active_camera_trigger_list_dtor(c: &mut Cpu, list: u32, flags: u32) -> R<()> {
    crate::triggeralgorithms::call_active_camera_trigger_list_clear(c, list)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, list)?;
    }
    Ok(())
}

// --- CameraTrigger_dtor (0x16c5a8). -----------------------------------------------------------

/// `void CameraTrigger_dtor(CameraTrigger* this, uint flags)` (0x16c5a8): free `this` with
/// `__builtin_delete` when `flags & 1` (no vtable store).
pub fn camera_trigger_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_active_camera_trigger_list_ctor(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_ctor)
}

fn e_active_camera_trigger_list_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(active_camera_trigger_list_ctor(c, a.d(0))))
}

fn a_active_camera_trigger_list_dtor(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_dtor)
}

fn e_active_camera_trigger_list_dtor(c: &mut Cpu, a: &Args) -> Done {
    active_camera_trigger_list_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_dtor(c: &mut Cpu) {
    adapt(c, e_camera_trigger_dtor)
}

fn e_camera_trigger_dtor(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTrigger_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c5a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_dtor)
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
        let ra = c.g[RA][0];
        let r = camera_trigger_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c5e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_dtor)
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
        let ra = c.g[RA][0];
        let r = active_camera_trigger_list_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c5d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_ctor)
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
        let v = active_camera_trigger_list_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        set_reg(c, V0, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_c5d0,
        a_active_camera_trigger_list_ctor,
        "ActiveCameraTriggerList_ctor",
    ),
    (
        0x0016_c5e0,
        a_active_camera_trigger_list_dtor,
        "ActiveCameraTriggerList_dtor",
    ),
    (0x0016_c5a8, a_camera_trigger_dtor, "CameraTrigger_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggervolumes`).
    const GATE: u32 = DATA + 0x48f0;
    const MAGIC: u32 = 0x5e32_0020;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const CTRL_UNWIND: u32 = FIX + 0x3f000;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    store_v0!(ctor_typed, a_active_camera_trigger_list_ctor);
    store_v0!(list_dtor_typed, a_active_camera_trigger_list_dtor);
    store_v0!(trigger_dtor_typed, a_camera_trigger_dtor);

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
        fake_clear s02 OVERRIDE_0016C628 f_0016c628__generated |c| {
            let v = 0x0c1e_a500 ^ c.g[A0][0] as u32;
            if maybe_unwind(c, ACTIVE_CAMERA_TRIGGER_LIST_CLEAR, v) {
                return;
            }
            answer(c, v);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let v = 0xde1e_7e50 ^ c.g[A0][0] as u32;
            if maybe_unwind(c, BUILTIN_DELETE, v) {
                return;
            }
            answer(c, v);
        };
    }

    // --- ActiveCameraTriggerList_ctor. ---------------------------------------------------------

    /// Reached: the head word cleared at `self`, and `self` returned whole with zero, canonical
    /// and noncanonical high words. Straight-line, no branches. Not reached: none.
    #[test]
    fn active_camera_trigger_list_ctor_boundary() {
        const ENTRY: u32 = 0x0016_c5d0;
        const SELF: u32 = FIX + 0x100;
        fakes::boundary_mapped(
            ctor_typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                c.bus.write64(RES, 0);
                let high = match seed % 3 {
                    0 => 0,
                    1 => 0x0000_0007_0000_0000,
                    _ => 0xffff_ffff_0000_0000,
                };
                let list = SELF + 8 * (seed % 4);
                c.bus.write32(list, r.next_u32() | 1);
                c.g[A0][0] = high | list as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ActiveCameraTriggerList_dtor. ---------------------------------------------------------

    /// Reached: flags bit 0 clear (clear only, no delete); bit 0 set (clear then delete, other
    /// flag bits ignored); unwind at `Clear`; unwind at `__builtin_delete`. Not reached: none.
    #[test]
    fn active_camera_trigger_list_dtor_boundary() {
        const ENTRY: u32 = 0x0016_c5e0;
        const SELF: u32 = FIX + 0x200;
        fakes::boundary_mapped(
            list_dtor_typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                c.bus.write64(RES, 0);
                arm(c);
                c.g[A0][0] = sx(SELF);
                let mode = seed % 8;
                let bit0 = match mode {
                    0 | 2 => 0u64,
                    1 | 3 => 1,
                    _ => (seed as u64) & 1,
                };
                let flags = ((r.next_u32() as u64) << 32) | (r.next_u32() as u64 & !1) | bit0;
                c.g[A1][0] = flags;
                c.bus.write32(
                    CTRL_UNWIND,
                    match mode {
                        2 => ACTIVE_CAMERA_TRIGGER_LIST_CLEAR,
                        3 => BUILTIN_DELETE,
                        _ => 0,
                    },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraTrigger_dtor. -------------------------------------------------------------------

    /// Reached: flags bit 0 clear (no call); bit 0 set (`__builtin_delete(this)`, other flag bits
    /// ignored); unwind at `__builtin_delete`. Not reached: none.
    #[test]
    fn camera_trigger_dtor_boundary() {
        const ENTRY: u32 = 0x0016_c5a8;
        const SELF: u32 = FIX + 0x300;
        fakes::boundary_mapped(
            trigger_dtor_typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                c.bus.write64(RES, 0);
                arm(c);
                c.g[A0][0] = sx(SELF);
                let mode = seed % 4;
                let bit0 = match mode {
                    1 | 3 => 1u64,
                    _ => 0,
                };
                let flags = ((r.next_u32() as u64) << 32) | (r.next_u32() as u64 & !1) | bit0;
                c.g[A1][0] = flags;
                c.bus
                    .write32(CTRL_UNWIND, if mode == 3 { BUILTIN_DELETE } else { 0 });
            },
            fakes::kernel_map,
            &[],
        );
    }
}

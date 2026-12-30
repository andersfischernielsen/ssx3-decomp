//! `src/camera/trigger/triggeralgorithms.cpp`, native (cluster n32, list
//! `list-n32-camera-triggeralgorithms-1`): the active camera trigger list (`Clear`, `ClearFlags`,
//! `Find`, `FindById`, `Add`, `Remove`) and the camera trigger manager (`ctor`, `dtor`, `Reset`,
//! `ResetActive`).
//!
//! The active list and its `0x10`-byte nodes stay in guest RAM where the register-level code
//! still reads them, through named offsets: the list keeps its head node pointer at `+0x0`; a
//! node keeps its key/pad word at `+0x0`, its next pointer at `+0x4` and its two flag words at
//! `+0x8`/`+0xc`. `FindById` reads a node's pad word as a pointer to a record whose first word is
//! the id and returns that record pointer; `Find` compares the pad word itself. Both compare the
//! whole 64-bit key register against the sign-extended loaded word. `Remove` also compares its
//! target as a whole 64-bit register and forwards it whole to `__builtin_delete` when it matches
//! the head.
//!
//! Calls into code that is still register-level (the allocator, `__builtin_delete`, the trigger
//! list and stack constructors/destructors/clearers, the manager purge/clear and the chase
//! controller reset) stay `gcall`s or whole-register `call_regs` calls by address so the call
//! logs match the old bodies'. Whole 64-bit lanes: the manager pointer forwarded whole by
//! `CameraTriggerMan_ctor` (also returned whole), `CameraTriggerMan_dtor` (to `RemoveAllTriggers`,
//! `CameraTriggerList_dtor` and `__builtin_delete`) and `CameraTriggerMan_Reset` (to `ClearData`),
//! plus `Remove`'s target.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the walks, stack frames and
//! callee-saved register spills, and the stale argument registers the old bodies leave for callees
//! that do not read them. Floats: none. Kernel services: none.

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

/// `__builtin_delete(ptr)` (`operator_delete`).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemAllocNamed(size, name, flags, align)`.
#[cfg(test)]
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `CameraTriggerList_ctor(list)`.
const CAMERA_TRIGGER_LIST_CTOR: u32 = 0x0016_bee8;
/// `CameraTriggerList_dtor(list, flags)`.
const CAMERA_TRIGGER_LIST_DTOR: u32 = 0x0016_bef8;
/// `CameraTriggerMan_ClearData(man)` (`cCameraTriggerList::init`).
const CLEAR_DATA: u32 = 0x0016_bf20;
/// `ActiveCameraTriggerList_ctor(list)`.
#[cfg(test)]
const ACTIVE_LIST_CTOR: u32 = 0x0016_c5d0;
/// `ActiveCameraTriggerList_dtor(list, flags)`.
#[cfg(test)]
const ACTIVE_LIST_DTOR: u32 = 0x0016_c5e0;
/// `ActiveCameraTriggerList_Clear(list)` (`cActiveTriggerList::purge`).
#[cfg(test)]
const ACTIVE_LIST_CLEAR: u32 = 0x0016_c628;
/// `CameraTriggerMan_RemoveAllTriggers(man)` (`cCameraTriggerMan::purge`).
const REMOVE_ALL_TRIGGERS: u32 = 0x0016_cbe0;
/// `CameraTriggerStack_Clear(stack)` (`cCameraTriggerStack::init`).
#[cfg(test)]
const TRIGGER_STACK_CLEAR: u32 = 0x0016_d200;
/// `CameraTriggerStack_ctor(stack)`.
#[cfg(test)]
const TRIGGER_STACK_CTOR: u32 = 0x0016_d210;
/// `Camera_resetChaseControllerSwitches()` (also `GameCamera_ResetAllChaseControllers`).
const RESET_CHASE_CONTROLLER_SWITCHES: u32 = 0x0015_dc18;

// --- Guest data. -------------------------------------------------------------------------------

/// The active trigger list's head node pointer (`cActiveTriggerList::m_head`).
const LIST_HEAD: u32 = 0x0;

// An active-list node (`sTriggerNode`, 0x10 bytes): key/pad word, next pointer, two flags.
const NODE_KEY: u32 = 0x0;
const NODE_NEXT: u32 = 0x4;
const NODE_FLAG_A: u32 = 0x8;
const NODE_FLAG_B: u32 = 0xc;

/// The id word of the record a node's pad points at.
const ITEM_ID: u32 = 0x0;

// `cCameraTriggerMan`: two active trigger lists and two trigger stacks.
const MAN_ACTIVE_LIST_0: u32 = 0x14;
const MAN_ACTIVE_LIST_1: u32 = 0x18;
const MAN_TRIGGER_STACK_0: u32 = 0x1c;
const MAN_TRIGGER_STACK_1: u32 = 0x3c;

// Allocator request for a node: size 0x10, tag `D_0045BF68`, flags 0x20000000, align 0.
const ALLOC_SIZE: u32 = 0x10;
const ALLOC_NAME: u32 = 0x0046_0000 - 0x4098;
const ALLOC_FLAGS: u32 = 0x2000_0000;
/// The destructor flags passed to `CameraTriggerList_dtor` by `CameraTriggerMan_dtor`.
const LIST_DTOR_FLAGS: u32 = 2;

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

// --- ActiveCameraTriggerList_Clear (0x16c628). ------------------------------------------------

/// `void ActiveCameraTriggerList_Clear(ActiveCameraTriggerList* list)` (0x16c628): delete every
/// node through `__builtin_delete` and set the head word to null. The next pointer is read before
/// the delete; an unwind leaves the head word as it was.
pub fn active_camera_trigger_list_clear(c: &mut Cpu, list: u32) -> R<()> {
    let head = rd32(c, list.wrapping_add(LIST_HEAD));
    if head == 0 {
        wr32(c, list.wrapping_add(LIST_HEAD), 0);
        return Ok(());
    }
    let mut node = head;
    loop {
        let next = rd32(c, node.wrapping_add(NODE_NEXT));
        ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
        if next == 0 {
            wr32(c, list.wrapping_add(LIST_HEAD), 0);
            break;
        }
        node = next;
    }
    Ok(())
}

// --- ActiveCameraTriggerList_ClearFlags (0x16c678). -------------------------------------------

/// `void ActiveCameraTriggerList_ClearFlags(ActiveCameraTriggerList* list)` (0x16c678): zero
/// both flag words of every node (`+0xc` then `+0x8` per node, in the old store order).
pub fn active_camera_trigger_list_clear_flags(c: &mut Cpu, list: u32) {
    let mut node = rd32(c, list.wrapping_add(LIST_HEAD));
    if node == 0 {
        return;
    }
    wr32(c, node.wrapping_add(NODE_FLAG_B), 0);
    loop {
        wr32(c, node.wrapping_add(NODE_FLAG_A), 0);
        node = rd32(c, node.wrapping_add(NODE_NEXT));
        if node == 0 {
            break;
        }
        wr32(c, node.wrapping_add(NODE_FLAG_B), 0);
    }
}

// --- ActiveCameraTriggerList_Find (0x16c6b0). -------------------------------------------------

/// `Node* ActiveCameraTriggerList_Find(ActiveCameraTriggerList* list, key)` (0x16c6b0): the
/// first node whose pad/key word equals `key`, or null. The key is compared as the whole 64-bit
/// register against the sign-extended loaded word.
pub fn active_camera_trigger_list_find(c: &mut Cpu, list: u32, key: u64) -> u32 {
    let mut node = rd32(c, list.wrapping_add(LIST_HEAD));
    if node == 0 {
        return 0;
    }
    loop {
        if sx(rd32(c, node.wrapping_add(NODE_KEY))) == key {
            return node;
        }
        node = rd32(c, node.wrapping_add(NODE_NEXT));
        if node == 0 {
            return 0;
        }
    }
}

// --- ActiveCameraTriggerList_FindById (0x16c6e0). ---------------------------------------------

/// `void* ActiveCameraTriggerList_FindById(ActiveCameraTriggerList* list, id)` (0x16c6e0): walk
/// the nodes, read each node's pad word as a pointer to a record, and return the first record
/// whose first word equals `id`, or null. The id is compared as the whole 64-bit register.
pub fn active_camera_trigger_list_find_by_id(c: &mut Cpu, list: u32, id: u64) -> u32 {
    let mut node = rd32(c, list.wrapping_add(LIST_HEAD));
    if node == 0 {
        return 0;
    }
    let mut item = rd32(c, node.wrapping_add(NODE_KEY));
    loop {
        if sx(rd32(c, item.wrapping_add(ITEM_ID))) == id {
            return item;
        }
        node = rd32(c, node.wrapping_add(NODE_NEXT));
        if node == 0 {
            return 0;
        }
        item = rd32(c, node.wrapping_add(NODE_KEY));
    }
}

// --- ActiveCameraTriggerList_Add (0x16c718). --------------------------------------------------

/// `Node* ActiveCameraTriggerList_Add(ActiveCameraTriggerList* list, item)` (0x16c718): allocate
/// a 0x10-byte node, push it at the head, set key/pad to `item`, next to the old head (read after
/// the allocation) and both flags to 1, and return the node.
pub fn active_camera_trigger_list_add(c: &mut Cpu, list: u32, item: u32) -> R<u32> {
    let new = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        ALLOC_SIZE,
        ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    let old_head = rd32(c, list.wrapping_add(LIST_HEAD));
    wr32(c, list.wrapping_add(LIST_HEAD), new);
    wr32(c, new.wrapping_add(NODE_KEY), item);
    wr32(c, new.wrapping_add(NODE_FLAG_A), 1);
    wr32(c, new.wrapping_add(NODE_NEXT), old_head);
    wr32(c, new.wrapping_add(NODE_FLAG_B), 1);
    Ok(new)
}

// --- ActiveCameraTriggerList_Remove (0x16c778). -----------------------------------------------

/// `Node* ActiveCameraTriggerList_Remove(ActiveCameraTriggerList* list, target)` (0x16c778):
/// unlink the node with pointer identity `target` and delete it, returning the new head (head
/// match), the re-read predecessor link (inner match), or null. The target is compared whole
/// 64-bit and forwarded whole to `__builtin_delete` on a head match.
pub fn active_camera_trigger_list_remove(c: &mut Cpu, list: u32, target: u64) -> R<u32> {
    let head = rd32(c, list.wrapping_add(LIST_HEAD));
    if sx(head) == target {
        let next = rd32(c, (target as u32).wrapping_add(NODE_NEXT));
        call_regs(c, BUILTIN_DELETE, [target, 0, 0, 0])?;
        wr32(c, list.wrapping_add(LIST_HEAD), next);
        return Ok(next);
    }
    let mut prev = head;
    let mut node = rd32(c, prev.wrapping_add(NODE_NEXT));
    if node == 0 {
        return Ok(0);
    }
    loop {
        if sx(node) == target {
            let next = rd32(c, node.wrapping_add(NODE_NEXT));
            wr32(c, prev.wrapping_add(NODE_NEXT), next);
            ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
            let result = rd32(c, prev.wrapping_add(NODE_NEXT));
            return Ok(result);
        }
        prev = node;
        node = rd32(c, node.wrapping_add(NODE_NEXT));
        if node == 0 {
            return Ok(0);
        }
    }
}

// --- CameraTriggerMan_ctor (0x16c800). --------------------------------------------------------

/// `CameraTriggerMan* CameraTriggerMan_ctor(CameraTriggerMan* self)` (0x16c800): construct the
/// trigger list, the two active trigger lists (`+0x14`, `+0x18`) and the two trigger stacks
/// (`+0x1c`, `+0x3c`), and return `self` whole.
pub fn camera_trigger_man_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let m = this as u32;
    call_regs(c, CAMERA_TRIGGER_LIST_CTOR, [this, 0, 0, 0])?;
    for i in 0..2u32 {
        crate::cameratriggervolumes::call_active_camera_trigger_list_ctor(
            c,
            m.wrapping_add(MAN_ACTIVE_LIST_0).wrapping_add(i * 4),
        )?;
    }
    for i in 0..2u32 {
        crate::cameratriggerman::call_camera_trigger_stack_ctor(
            c,
            m.wrapping_add(MAN_TRIGGER_STACK_0).wrapping_add(i * 0x20),
        )?;
    }
    Ok(this)
}

// --- CameraTriggerMan_dtor (0x16c888). --------------------------------------------------------

/// `void CameraTriggerMan_dtor(CameraTriggerMan* self, flags)` (0x16c888): remove all triggers,
/// destroy both active trigger lists (`+0x18` then `+0x14`, flags 0), destroy the trigger list
/// with flags 2, and free `self` with `__builtin_delete` when `flags & 1`. The manager pointer is
/// forwarded whole to `RemoveAllTriggers`, `CameraTriggerList_dtor` and `__builtin_delete`.
pub fn camera_trigger_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let m = this as u32;
    call_regs(c, REMOVE_ALL_TRIGGERS, [this, 0, 0, 0])?;
    let first = m.wrapping_add(MAN_ACTIVE_LIST_0);
    if first != 0 {
        let last = m.wrapping_add(MAN_ACTIVE_LIST_1);
        if first != last {
            let mut p = last;
            loop {
                crate::cameratriggervolumes::call_active_camera_trigger_list_dtor(c, p, 0)?;
                let more = first != p;
                p = p.wrapping_sub(4);
                if !more {
                    break;
                }
            }
        }
    }
    call_regs(
        c,
        CAMERA_TRIGGER_LIST_DTOR,
        [this, LIST_DTOR_FLAGS as u64, 0, 0],
    )?;
    if flags & 1 == 0 {
        set_ret(c, 0);
    } else {
        call_regs(c, BUILTIN_DELETE, [this, 0, 0, 0])?;
    }
    Ok(())
}

// --- CameraTriggerMan_Reset (0x16c918). -------------------------------------------------------

/// `void CameraTriggerMan_Reset(CameraTriggerMan* self)` (0x16c918): clear the trigger list
/// data, purge both active trigger lists and clear both trigger stacks, then reset the chase
/// controller switches. The manager pointer is forwarded whole to `ClearData`.
pub fn camera_trigger_man_reset(c: &mut Cpu, man: u64) -> R<()> {
    let m = man as u32;
    call_regs(c, CLEAR_DATA, [man, 0, 0, 0])?;
    call_active_camera_trigger_list_clear(c, m.wrapping_add(MAN_ACTIVE_LIST_0))?;
    call_active_camera_trigger_list_clear(c, m.wrapping_add(MAN_ACTIVE_LIST_1))?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(MAN_TRIGGER_STACK_0),
    )?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(MAN_TRIGGER_STACK_1),
    )?;
    gcall(c, RESET_CHASE_CONTROLLER_SWITCHES, NO_ARGS)?;
    Ok(())
}

// --- CameraTriggerMan_ResetActive (0x16c968). -------------------------------------------------

/// `void CameraTriggerMan_ResetActive(CameraTriggerMan* self)` (0x16c968): purge both active
/// trigger lists, re-clear both trigger stacks and reset the chase controller switches.
pub fn camera_trigger_man_reset_active(c: &mut Cpu, man: u32) -> R<()> {
    let m = man;
    call_active_camera_trigger_list_clear(c, m.wrapping_add(MAN_ACTIVE_LIST_0))?;
    call_active_camera_trigger_list_clear(c, m.wrapping_add(MAN_ACTIVE_LIST_1))?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(MAN_TRIGGER_STACK_0),
    )?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(
        c,
        m.wrapping_add(MAN_TRIGGER_STACK_1),
    )?;
    gcall(c, RESET_CHASE_CONTROLLER_SWITCHES, NO_ARGS)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_active_camera_trigger_list_clear(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_clear)
}

fn e_active_camera_trigger_list_clear(c: &mut Cpu, a: &Args) -> Done {
    active_camera_trigger_list_clear(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_active_camera_trigger_list_clear_flags(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_clear_flags)
}

fn e_active_camera_trigger_list_clear_flags(c: &mut Cpu, a: &Args) -> Done {
    active_camera_trigger_list_clear_flags(c, a.w(0));
    Ok(Out::VOID)
}

fn a_active_camera_trigger_list_find(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_find)
}

fn e_active_camera_trigger_list_find(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(active_camera_trigger_list_find(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_active_camera_trigger_list_find_by_id(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_find_by_id)
}

fn e_active_camera_trigger_list_find_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(active_camera_trigger_list_find_by_id(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_active_camera_trigger_list_add(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_add)
}

fn e_active_camera_trigger_list_add(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(active_camera_trigger_list_add(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_active_camera_trigger_list_remove(c: &mut Cpu) {
    adapt(c, e_active_camera_trigger_list_remove)
}

fn e_active_camera_trigger_list_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(active_camera_trigger_list_remove(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_camera_trigger_man_ctor(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_ctor)
}

fn e_camera_trigger_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(camera_trigger_man_ctor(c, a.d(0))?))
}

fn a_camera_trigger_man_dtor(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_dtor)
}

fn e_camera_trigger_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_reset(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_reset)
}

fn e_camera_trigger_man_reset(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_reset(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_reset_active(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_reset_active)
}

fn e_camera_trigger_man_reset_active(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_reset_active(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ActiveCameraTriggerList_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_clear(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c628;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_clear)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = active_camera_trigger_list_clear(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_ClearFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_clear_flags(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_clear_flags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        active_camera_trigger_list_clear_flags(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_Find called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_find(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c6b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_find)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = active_camera_trigger_list_find(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_FindById called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_find_by_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c6e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_find_by_id)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = active_camera_trigger_list_find_by_id(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_Add called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_add(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_add)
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
        let r = active_camera_trigger_list_add(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ActiveCameraTriggerList_Remove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_active_camera_trigger_list_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c778;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_active_camera_trigger_list_remove)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        let r = active_camera_trigger_list_remove(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_ctor)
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
        let r = camera_trigger_man_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = camera_trigger_man_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c918;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_reset)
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
        let r = camera_trigger_man_reset(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_ResetActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_reset_active(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_reset_active)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = camera_trigger_man_reset_active(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_c628,
        a_active_camera_trigger_list_clear,
        "ActiveCameraTriggerList_Clear",
    ),
    (
        0x0016_c678,
        a_active_camera_trigger_list_clear_flags,
        "ActiveCameraTriggerList_ClearFlags",
    ),
    (
        0x0016_c6b0,
        a_active_camera_trigger_list_find,
        "ActiveCameraTriggerList_Find",
    ),
    (
        0x0016_c6e0,
        a_active_camera_trigger_list_find_by_id,
        "ActiveCameraTriggerList_FindById",
    ),
    (
        0x0016_c718,
        a_active_camera_trigger_list_add,
        "ActiveCameraTriggerList_Add",
    ),
    (
        0x0016_c778,
        a_active_camera_trigger_list_remove,
        "ActiveCameraTriggerList_Remove",
    ),
    (
        0x0016_c800,
        a_camera_trigger_man_ctor,
        "CameraTriggerMan_ctor",
    ),
    (
        0x0016_c888,
        a_camera_trigger_man_dtor,
        "CameraTriggerMan_dtor",
    ),
    (
        0x0016_c918,
        a_camera_trigger_man_reset,
        "CameraTriggerMan_Reset",
    ),
    (
        0x0016_c968,
        a_camera_trigger_man_reset_active,
        "CameraTriggerMan_ResetActive",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `triggeralgorithms`).
    const GATE: u32 = DATA + 0x4900;
    const MAGIC: u32 = 0x5e32_0021;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    /// Fake controls inside the private fixture range.
    const CTRL: u32 = FIX + 0x3f000;
    const CTRL_ALLOC: u32 = CTRL;
    const CTRL_UNWIND: u32 = CTRL + 4;

    const NODE_SIZE: u32 = 0x10;

    const ANSWER_CLEAR: u32 = 0x0c1e_a500;
    const ANSWER_DELETE: u32 = 0x0de1_e7e5;
    const ANSWER_LIST_CTOR: u32 = 0x16be_e800;
    const ANSWER_ACTIVE_CTOR: u32 = 0x16c5_d000;
    const ANSWER_STACK_CTOR: u32 = 0x16d2_1000;
    const ANSWER_ACTIVE_DTOR: u32 = 0x16c5_e000;
    const ANSWER_LIST_DTOR: u32 = 0x16be_f800;
    const ANSWER_REMOVE_ALL: u32 = 0x16cb_e000;
    const ANSWER_CLEAR_DATA: u32 = 0x16bf_2000;
    const ANSWER_STACK_CLEAR: u32 = 0x16d2_0000;
    const ANSWER_RESET_CHASE: u32 = 0x1234_5678;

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

    store_v0!(clear_typed, a_active_camera_trigger_list_clear);
    store_v0!(clear_flags_typed, a_active_camera_trigger_list_clear_flags);
    store_v0!(find_typed, a_active_camera_trigger_list_find);
    store_v0!(find_by_id_typed, a_active_camera_trigger_list_find_by_id);
    store_v0!(add_typed, a_active_camera_trigger_list_add);
    store_v0!(remove_typed, a_active_camera_trigger_list_remove);
    store_v0!(ctor_typed, a_camera_trigger_man_ctor);
    store_v0!(dtor_typed, a_camera_trigger_man_dtor);
    store_v0!(reset_typed, a_camera_trigger_man_reset);
    store_v0!(reset_active_typed, a_camera_trigger_man_reset_active);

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
            if maybe_unwind(c, ACTIVE_LIST_CLEAR, ANSWER_CLEAR) {
                return;
            }
            answer(c, ANSWER_CLEAR);
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let ptr = c.bus.read32(CTRL_ALLOC);
            if maybe_unwind(c, EA_MEM_ALLOC_NAMED, ptr) {
                return;
            }
            answer(c, ptr);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            if maybe_unwind(c, BUILTIN_DELETE, ANSWER_DELETE) {
                return;
            }
            answer(c, ANSWER_DELETE);
        };
        fake_list_ctor s02 OVERRIDE_0016BEE8 f_0016bee8__generated |c| {
            if maybe_unwind(c, CAMERA_TRIGGER_LIST_CTOR, ANSWER_LIST_CTOR) {
                return;
            }
            answer(c, ANSWER_LIST_CTOR);
        };
        fake_active_ctor s02 OVERRIDE_0016C5D0 f_0016c5d0__generated |c| {
            if maybe_unwind(c, ACTIVE_LIST_CTOR, ANSWER_ACTIVE_CTOR) {
                return;
            }
            answer(c, ANSWER_ACTIVE_CTOR);
        };
        fake_stack_ctor s02 OVERRIDE_0016D210 f_0016d210__generated |c| {
            if maybe_unwind(c, TRIGGER_STACK_CTOR, ANSWER_STACK_CTOR) {
                return;
            }
            answer(c, ANSWER_STACK_CTOR);
        };
        fake_remove_all s02 OVERRIDE_0016CBE0 f_0016cbe0__generated |c| {
            if maybe_unwind(c, REMOVE_ALL_TRIGGERS, ANSWER_REMOVE_ALL) {
                return;
            }
            answer(c, ANSWER_REMOVE_ALL);
        };
        fake_active_dtor s02 OVERRIDE_0016C5E0 f_0016c5e0__generated |c| {
            if maybe_unwind(c, ACTIVE_LIST_DTOR, ANSWER_ACTIVE_DTOR) {
                return;
            }
            answer(c, ANSWER_ACTIVE_DTOR);
        };
        fake_list_dtor s02 OVERRIDE_0016BEF8 f_0016bef8__generated |c| {
            if maybe_unwind(c, CAMERA_TRIGGER_LIST_DTOR, ANSWER_LIST_DTOR) {
                return;
            }
            answer(c, ANSWER_LIST_DTOR);
        };
        fake_clear_data s02 OVERRIDE_0016BF20 f_0016bf20__generated |c| {
            if maybe_unwind(c, CLEAR_DATA, ANSWER_CLEAR_DATA) {
                return;
            }
            answer(c, ANSWER_CLEAR_DATA);
        };
        fake_stack_clear s02 OVERRIDE_0016D200 f_0016d200__generated |c| {
            if maybe_unwind(c, TRIGGER_STACK_CLEAR, ANSWER_STACK_CLEAR) {
                return;
            }
            answer(c, ANSWER_STACK_CLEAR);
        };
        fake_reset_chase s01 OVERRIDE_0015DC18 f_0015dc18__generated |c| {
            if maybe_unwind(c, RESET_CHASE_CONTROLLER_SWITCHES, ANSWER_RESET_CHASE) {
                return;
            }
            answer(c, ANSWER_RESET_CHASE);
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

    /// Build a chain of `count` 0x10-byte nodes at `base` and store its head at `list` (null
    /// when `count` is zero); every node gets a random key and nonzero flags.
    fn chain(c: &mut Cpu, r: &mut Rng, list: u32, base: u32, count: u32) -> u32 {
        if count == 0 {
            put32(c, list, 0);
            return 0;
        }
        for i in 0..count {
            let node = base + i * NODE_SIZE;
            put32(c, node + NODE_KEY, r.next_u32());
            put32(
                c,
                node + NODE_NEXT,
                if i + 1 < count { node + NODE_SIZE } else { 0 },
            );
            put32(c, node + NODE_FLAG_A, r.next_u32() | 1);
            put32(c, node + NODE_FLAG_B, r.next_u32() | 1);
        }
        put32(c, list, base);
        base
    }

    // --- ActiveCameraTriggerList_Clear. --------------------------------------------------------

    /// Reached: empty list (head stored 0, v0 untouched); one node (delete then head cleared);
    /// two to four nodes (each deleted in order, head cleared at the end); list pointer with a
    /// noncanonical high word; unwind at the first delete (head left pointing at the node, RAM
    /// otherwise untouched). Not reached: none (the unwind stops at the first delete call).
    #[test]
    fn active_camera_trigger_list_clear_boundary() {
        run(clear_typed, 0x0016_c628, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let base = FIX + 0x2000 + 0x100 * (seed % 4);
            fill(c, r, list, 4);
            let nodes = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 3 + (seed % 2),
            };
            chain(c, r, list, base, nodes);
            let high = if seed % 3 == 0 {
                0x0000_0009_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | list as u64);
            put32(
                c,
                CTRL_UNWIND,
                if seed % 8 == 7 { BUILTIN_DELETE } else { 0 },
            );
        });
    }

    // --- ActiveCameraTriggerList_ClearFlags. ---------------------------------------------------

    /// Reached: empty list (no store); one node; two to four nodes (both flag words zeroed on
    /// every node); list pointer with a noncanonical high word. Not reached: none.
    #[test]
    fn active_camera_trigger_list_clear_flags_boundary() {
        run(clear_flags_typed, 0x0016_c678, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let base = FIX + 0x2000 + 0x100 * (seed % 4);
            fill(c, r, list, 4);
            let nodes = [0u32, 1, 2, 4][(seed % 4) as usize];
            chain(c, r, list, base, nodes);
            let high = if seed % 3 == 0 {
                0x0000_0005_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | list as u64);
        });
    }

    // --- ActiveCameraTriggerList_Find. ---------------------------------------------------------

    /// Reached: empty list; match at head, middle and last node; no match after walking the
    /// whole chain; whole 64-bit key compare: low word matching with a noncanonical high word
    /// (no match), zero-extended negative key (no match), sign-extended negative key (match).
    /// Not reached: none.
    #[test]
    fn active_camera_trigger_list_find_boundary() {
        run(find_typed, 0x0016_c6b0, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let base = FIX + 0x2000 + 0x100 * (seed % 4);
            fill(c, r, list, 4);
            let nodes = [0u32, 1, 2, 3, 4][((seed / 4) % 5) as usize];
            chain(c, r, list, base, nodes);
            let keys = [0x0000_0011u32, 0x8000_0022, 0xffff_fff3, r.next_u32()];
            for i in 0..nodes {
                put32(c, base + i * NODE_SIZE + NODE_KEY, keys[i as usize]);
            }
            let key: u64 = if nodes == 0 {
                sx(0x0000_0011)
            } else {
                let last_key = keys[(nodes - 1) as usize];
                match (seed / 20) % 6 {
                    0 => sx(keys[0]),
                    1 => sx(last_key),
                    2 => sx(keys[(seed as usize) % nodes as usize]),
                    3 => {
                        let canon = sx(keys[0]);
                        let bad = if canon >> 32 == 0 {
                            0x0000_0005_0000_0000
                        } else {
                            0
                        };
                        bad | keys[0] as u64
                    }
                    4 => {
                        if nodes > 1 {
                            keys[1] as u64
                        } else {
                            sx(keys[0]).wrapping_neg()
                        }
                    }
                    _ => sx(r.next_u32()),
                }
            };
            put_raw(c, A0, sx(list));
            put_raw(c, A1, key);
        });
    }

    // --- ActiveCameraTriggerList_FindById. -----------------------------------------------------

    /// Reached: empty list; match at head, middle and last node (returning the item pointer);
    /// no match after walking the whole chain; whole 64-bit id compare with a noncanonical high
    /// word, a zero-extended negative id and a sign-extended negative id. Not reached: none.
    #[test]
    fn active_camera_trigger_list_find_by_id_boundary() {
        run(find_by_id_typed, 0x0016_c6e0, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let base = FIX + 0x2000 + 0x100 * (seed % 4);
            let items = FIX + 0x4000 + 0x100 * (seed % 4);
            fill(c, r, list, 4);
            fill(c, r, items, 0x10);
            let nodes = [0u32, 1, 2, 3, 4][((seed / 4) % 5) as usize];
            chain(c, r, list, base, nodes);
            let ids = [0x0000_0011u32, 0x8000_0022, 0xffff_fff3, r.next_u32()];
            for i in 0..nodes {
                let node = base + i * NODE_SIZE;
                let item = items + i * NODE_SIZE;
                put32(c, node + NODE_KEY, item);
                put32(c, item + ITEM_ID, ids[i as usize]);
            }
            let key: u64 = if nodes == 0 {
                sx(0x0000_0011)
            } else {
                let last_id = ids[(nodes - 1) as usize];
                match (seed / 20) % 6 {
                    0 => sx(ids[0]),
                    1 => sx(last_id),
                    2 => sx(ids[(seed as usize) % nodes as usize]),
                    3 => {
                        let canon = sx(ids[0]);
                        let bad = if canon >> 32 == 0 {
                            0x0000_0005_0000_0000
                        } else {
                            0
                        };
                        bad | ids[0] as u64
                    }
                    4 => {
                        if nodes > 1 {
                            ids[1] as u64
                        } else {
                            sx(ids[0]).wrapping_neg()
                        }
                    }
                    _ => sx(r.next_u32()),
                }
            };
            put_raw(c, A0, sx(list));
            put_raw(c, A1, key);
        });
    }

    // --- ActiveCameraTriggerList_Add. ----------------------------------------------------------

    /// Reached: null and non-null old head; allocation returning a separate node and the list
    /// itself (overlapping stores, same order); noncanonical list high word; item high word
    /// ignored (low word stored); unwind at the allocator (no stores). Not reached: none.
    #[test]
    fn active_camera_trigger_list_add_boundary() {
        run(add_typed, 0x0016_c718, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let node = FIX + 0x2000 + 0x40 * (seed % 4);
            fill(c, r, list, 4);
            fill(c, r, node, 4);
            let old_head = match seed % 3 {
                0 => 0,
                1 => FIX + 0x3000,
                _ => node,
            };
            put32(c, list, old_head);
            let alloc = if seed % 4 == 0 { list } else { node };
            put32(c, CTRL_ALLOC, alloc);
            let high = if seed % 3 == 0 {
                0x0000_0003_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | list as u64);
            let item = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put_raw(c, A1, item);
            put32(
                c,
                CTRL_UNWIND,
                if seed % 9 == 8 { EA_MEM_ALLOC_NAMED } else { 0 },
            );
        });
    }

    // --- ActiveCameraTriggerList_Remove. -------------------------------------------------------

    /// Reached: empty list (walk returns 0); head match with one node and with more nodes;
    /// inner match at second/middle/last node; no match; noncanonical low-word-matching target
    /// (whole 64-bit compare misses); unwind at the head-match delete (head unchanged) and at
    /// the inner-match delete (predecessor link already relinked). Not reached: none.
    #[test]
    fn active_camera_trigger_list_remove_boundary() {
        run(remove_typed, 0x0016_c778, SEEDS, &|c, r, seed| {
            let list = FIX + 0x1000 + 0x40 * (seed % 4);
            let base = FIX + 0x2000 + 0x100 * (seed % 4);
            fill(c, r, list, 4);
            let nodes = [0u32, 1, 2, 3, 4][((seed / 4) % 5) as usize];
            chain(c, r, list, base, nodes);
            let missing = FIX + 0x3500;
            let last = if nodes > 0 {
                base + (nodes - 1) * NODE_SIZE
            } else {
                missing
            };
            let second = if nodes > 1 { base + NODE_SIZE } else { missing };
            let target: u64 = if nodes == 0 {
                sx(missing)
            } else {
                match seed % 8 {
                    0 | 6 => sx(base),
                    1 | 7 => sx(second),
                    2 => sx(last),
                    3 => sx(missing),
                    4 => {
                        let canon = sx(base);
                        let bad = if canon >> 32 == 0 {
                            0x0000_0006_0000_0000
                        } else {
                            0
                        };
                        bad | base as u64
                    }
                    _ => sx(base + NODE_SIZE * ((seed / 8) % nodes)),
                }
            };
            put_raw(c, A0, sx(list));
            put_raw(c, A1, target);
            put32(
                c,
                CTRL_UNWIND,
                if (seed / 8) % 4 == 3 {
                    BUILTIN_DELETE
                } else {
                    0
                },
            );
        });
    }

    // --- CameraTriggerMan_ctor. ----------------------------------------------------------------

    /// Reached: all five constructor calls in order (list ctor with whole manager, two active
    /// list ctors at +0x14/+0x18, two stack ctors at +0x1c/+0x3c), manager returned whole
    /// (canonical and noncanonical high words), and unwind at the list, active-list and stack
    /// constructors. Not reached: none.
    #[test]
    fn camera_trigger_man_ctor_boundary() {
        run(ctor_typed, 0x0016_c800, SEEDS, &|c, r, seed| {
            let man = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, man, 0x20);
            let high = if seed % 3 == 0 {
                0x0000_0007_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | man as u64);
            put32(
                c,
                CTRL_UNWIND,
                match seed % 8 {
                    0 => CAMERA_TRIGGER_LIST_CTOR,
                    1 => ACTIVE_LIST_CTOR,
                    2 => TRIGGER_STACK_CTOR,
                    _ => 0,
                },
            );
        });
    }

    // --- CameraTriggerMan_dtor. ----------------------------------------------------------------

    /// Reached: both active trigger lists destroyed (+0x18 then +0x14, flags 0), trigger list
    /// destroyed with flags 2, `flags & 1` clear (no delete, v0 = 0) and set (delete, v0 =
    /// delete answer), other flag bits and high words ignored, canonical and noncanonical
    /// manager high words forwarded whole, manager `0xffffffec` (first address wraps to 0,
    /// skipping the list dtors), and unwind at each distinct target. Not reached: the impossible
    /// `first == last` check (`0x14 != 0x1c` modulo 2^32).
    #[test]
    fn camera_trigger_man_dtor_boundary() {
        run(dtor_typed, 0x0016_c888, SEEDS, &|c, r, seed| {
            let man = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, man, 0x20);
            let special = seed % 32 == 31;
            let low = if special { 0xffff_ffecu32 } else { man };
            let high = if special {
                0xffff_ffff_0000_0000
            } else if seed % 3 == 0 {
                0x0000_0004_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | low as u64);
            let flags =
                ((r.next_u32() as u64) << 32) | (r.next_u32() as u64 & !1) | (seed % 2) as u64;
            put_raw(c, A1, flags);
            put32(
                c,
                CTRL_UNWIND,
                match seed % 8 {
                    0 => REMOVE_ALL_TRIGGERS,
                    1 => ACTIVE_LIST_DTOR,
                    2 => CAMERA_TRIGGER_LIST_DTOR,
                    3 => BUILTIN_DELETE,
                    _ => 0,
                },
            );
        });
    }

    // --- CameraTriggerMan_Reset. ---------------------------------------------------------------

    /// Reached: ClearData (with the whole manager), both active-list clears, both stack clears
    /// and the chase reset in order; canonical and noncanonical manager high words; unwind at
    /// each distinct target (`ClearData`, active-list clear, stack clear, chase reset). Not
    /// reached: none.
    #[test]
    fn camera_trigger_man_reset_boundary() {
        run(reset_typed, 0x0016_c918, SEEDS, &|c, r, seed| {
            let man = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, man, 0x20);
            let high = if seed % 3 == 0 {
                0x0000_0002_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | man as u64);
            put_raw(c, A1, ((r.next_u32() as u64) << 32) | r.next_u32() as u64);
            put32(
                c,
                CTRL_UNWIND,
                match seed % 8 {
                    0 => CLEAR_DATA,
                    1 => ACTIVE_LIST_CLEAR,
                    2 => TRIGGER_STACK_CLEAR,
                    3 => RESET_CHASE_CONTROLLER_SWITCHES,
                    _ => 0,
                },
            );
        });
    }

    // --- CameraTriggerMan_ResetActive. ---------------------------------------------------------

    /// Reached: both active-list clears, both stack clears and the chase reset in order; manager
    /// with canonical and noncanonical high words (low word only); unwind at each distinct target
    /// (active-list clear, stack clear, chase reset). Not reached: none.
    #[test]
    fn camera_trigger_man_reset_active_boundary() {
        run(reset_active_typed, 0x0016_c968, SEEDS, &|c, r, seed| {
            let man = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, r, man, 0x20);
            let high = if seed % 3 == 0 {
                0x0000_0002_0000_0000
            } else {
                0
            };
            put_raw(c, A0, high | man as u64);
            put32(
                c,
                CTRL_UNWIND,
                match seed % 8 {
                    0 => ACTIVE_LIST_CLEAR,
                    1 => TRIGGER_STACK_CLEAR,
                    2 => RESET_CHASE_CONTROLLER_SWITCHES,
                    _ => 0,
                },
            );
        });
    }
}

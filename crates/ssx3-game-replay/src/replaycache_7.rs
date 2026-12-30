//! `src/replay/replaycache.cpp`, part 7, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replaycache-7`): the replay's static initialiser, the instrument-sequence
//! (`InSeq`) channel-list walkers and accessors, and the sequence-instance destructor and speed
//! setter.
//!
//! The list walkers read the typed `cInSeq` (its used list, `mpScriptUsed`) and its pool nodes
//! (`tScriptMainNode`: `index`, `pNext`), and the speed setter writes the typed player
//! (`cScriptPlayerMain::mPlaySpeed`), through `ssx3_game_base::inseq_state`. The block getters
//! read the loaded script data (out of scope: raw).
//!
//! Every callee (and every function of this file or of its neighbours that another function
//! here calls) is a `gcall` by address, so the call logs match the old bodies'.
//!
//! `Replay_StaticInitDestroy` was a 590-line straight-line body; its final effect is a set of
//! stores to static data (vector constants at `0x4d33f0..0x4d3770`, a table of 14 byte pairs at
//! `gp + 0x2078`) with no calls, so it is written as tables of those stores.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, the
//! stale argument registers the old bodies pass on to callees that take fewer arguments, the
//! stack saves of the static initialiser, and the register leftovers.

/// `Replay_StaticInitDestroy(construct, priority)`.
#[cfg(test)]
const REPLAY_STATIC_INIT_DESTROY: u32 = 0x0027_18e8;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{read_in_seq, read_script_main_node, with_script_player};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `InSeq_HeapDelete(p)` (`operator delete`).
const INSEQ_HEAP_DELETE: u32 = 0x0027_24e8;
/// `InSeq_FreeSequence(self, sequence)`.
#[cfg(test)]
const INSEQ_FREE_SEQUENCE: u32 = 0x0027_29a8;
/// `InSeq_Play(self, sequence, arg)`.
#[cfg(test)]
const INSEQ_PLAY: u32 = 0x0027_2ad0;
/// `InSeq_Stop(self, sequence)`.
const INSEQ_STOP: u32 = 0x0027_2b58;
/// `InSeq_Pause(self, id)`.
const INSEQ_PAUSE: u32 = 0x0027_2bd0;
/// `InSeq_Resume(self, id)`.
const INSEQ_RESUME: u32 = 0x0027_2c48;
/// `InSeq_GetInstance(self, id)`.
const INSEQ_GET_INSTANCE: u32 = 0x0027_2cc0;
/// `InSeq_BlockGetField4(block)`.
#[cfg(test)]
const INSEQ_BLOCK_GET_FIELD4: u32 = 0x0027_4398;
/// `InSeq_InstanceRelease(instance, flags)` (`cScriptPlayerMain_DeInit`).
#[cfg(test)]
const INSEQ_INSTANCE_RELEASE: u32 = 0x0027_46f8;
/// `InSeq_InstancePause(instance)`.
#[cfg(test)]
const INSEQ_INSTANCE_PAUSE: u32 = 0x0027_49e8;
/// `InSeq_InstanceResume(instance)`.
#[cfg(test)]
const INSEQ_INSTANCE_RESUME: u32 = 0x0027_4a08;
/// `InSeq_InstanceGetData(instance)`.
const INSEQ_INSTANCE_GET_DATA: u32 = 0x0027_4c58;
/// `InSeq_InstanceGetOwner(instance)`.
const INSEQ_INSTANCE_GET_OWNER: u32 = 0x0027_4c60;
/// `InSeq_GetChannelCount(sequence)`.
const INSEQ_GET_CHANNEL_COUNT: u32 = 0x0027_4c68;
/// `InSeq_FindChannelData(sequence, index)`.
#[cfg(test)]
const INSEQ_FIND_CHANNEL_DATA: u32 = 0x0027_4d90;
/// `operator delete(p)`.
#[cfg(test)]
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data. --------------------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_VALUE: u32 = 0x004a_30f0;
/// `Replay_StaticInitDestroy` only acts for this priority.
const STATIC_INIT_PRIORITY: u32 = 0xffff;
/// The table of byte pairs the initialiser writes: 14 entries of 8 bytes from `gp + 0x2078`,
/// entry `k` holding the word `k * 0x101`; two zero words precede it.
const PAIR_TABLE_HEAD: u32 = 0x2070;
const PAIR_TABLE: u32 = 0x2078;
const PAIR_ENTRIES: u32 = 14;
const PAIR_STRIDE: u32 = 8;
// A sequence block table: the block table entry is `seq + 4 * index`, its word at `+8` is the
// offset of the block header from `seq`; the header's 16-bit kind is at `+0` and the payload
// at `+8`.
const BLOCK_ENTRY_OFFSET: u32 = 0x8;
const BLOCK_PAYLOAD: u32 = 0x8;
/// A header whose kind is below this has no payload.
const BLOCK_MIN_PAYLOAD_KIND: u32 = 9;
const BLOCK_FIELD4: u32 = 0x4;

/// Static vector words copied from the constant pool: (destination, offset from `gp`).
const POOL_COPIES: [(u32, i32); 72] = [
    (0x004d3400, -0x4918),
    (0x004d3410, -0x4914),
    (0x004d3420, -0x4910),
    (0x004d3424, -0x48f0),
    (0x004d3428, -0x48ec),
    (0x004d342c, -0x490c),
    (0x004d3430, -0x4908),
    (0x004d3434, -0x48e8),
    (0x004d3438, -0x48e4),
    (0x004d3440, -0x4904),
    (0x004d3450, -0x4900),
    (0x004d3454, -0x48e0),
    (0x004d3458, -0x48dc),
    (0x004d345c, -0x48fc),
    (0x004d3460, -0x48f8),
    (0x004d3464, -0x48d8),
    (0x004d3470, -0x48f4),
    (0x004d3474, -0x48d4),
    (0x004d3478, -0x48c4),
    (0x004d3480, -0x48d0),
    (0x004d3484, -0x48c0),
    (0x004d3488, -0x48bc),
    (0x004d348c, -0x48cc),
    (0x004d34b4, -0x48c8),
    (0x004d34b8, -0x48b8),
    (0x004d34bc, -0x48c8),
    (0x004d3544, -0x48ac),
    (0x004d3548, -0x48a8),
    (0x004d354c, -0x48b4),
    (0x004d3558, -0x48a4),
    (0x004d3560, -0x48b0),
    (0x004d3564, -0x48a0),
    (0x004d3568, -0x489c),
    (0x004d3588, -0x4884),
    (0x004d3594, -0x4880),
    (0x004d3598, -0x487c),
    (0x004d35a4, -0x4878),
    (0x004d35a8, -0x4874),
    (0x004d35ac, -0x4898),
    (0x004d35b4, -0x486c),
    (0x004d35b8, -0x4870),
    (0x004d35c4, -0x4890),
    (0x004d35cc, -0x4894),
    (0x004d35f4, -0x488c),
    (0x004d35f8, -0x4888),
    (0x004d3614, -0x4858),
    (0x004d3640, -0x4868),
    (0x004d3654, -0x4854),
    (0x004d3658, -0x4850),
    (0x004d365c, -0x4864),
    (0x004d3664, -0x484c),
    (0x004d366c, -0x4860),
    (0x004d3678, -0x4848),
    (0x004d3684, -0x4844),
    (0x004d368c, -0x485c),
    (0x004d36a4, -0x486c),
    (0x004d36ac, -0x486c),
    (0x004d36e4, -0x4838),
    (0x004d36ec, -0x4840),
    (0x004d36f8, -0x4834),
    (0x004d36fc, -0x483c),
    (0x004d3708, -0x4830),
    (0x004d3714, -0x482c),
    (0x004d3718, -0x4828),
    (0x004d3724, -0x481c),
    (0x004d3728, -0x4818),
    (0x004d3734, -0x4814),
    (0x004d3738, -0x4810),
    (0x004d373c, -0x4824),
    (0x004d3744, -0x480c),
    (0x004d3748, -0x4808),
    (0x004d374c, -0x4820),
];

/// Static vector words set to a constant (0.0, 0.5 or 1.0 as bits): (destination, value).
const CONST_WORDS: [(u32, u32); 152] = [
    (0x004d33f0, 0x3f800000),
    (0x004d33f4, 0x3f800000),
    (0x004d33f8, 0x3f800000),
    (0x004d33fc, 0x3f000000),
    (0x004d3404, 0x3f800000),
    (0x004d3408, 0x3f800000),
    (0x004d340c, 0x00000000),
    (0x004d3414, 0x3f800000),
    (0x004d3418, 0x3f800000),
    (0x004d341c, 0x00000000),
    (0x004d343c, 0x00000000),
    (0x004d3444, 0x3f800000),
    (0x004d3448, 0x3f800000),
    (0x004d344c, 0x00000000),
    (0x004d3468, 0x3f800000),
    (0x004d346c, 0x3f800000),
    (0x004d347c, 0x00000000),
    (0x004d3490, 0x3f800000),
    (0x004d3494, 0x3f800000),
    (0x004d3498, 0x3f800000),
    (0x004d349c, 0x3f800000),
    (0x004d34a0, 0x3f800000),
    (0x004d34a4, 0x00000000),
    (0x004d34a8, 0x00000000),
    (0x004d34ac, 0x00000000),
    (0x004d34b0, 0x3f800000),
    (0x004d34c0, 0x3f800000),
    (0x004d34c4, 0x3f800000),
    (0x004d34c8, 0x3f800000),
    (0x004d34cc, 0x3f800000),
    (0x004d34d0, 0x3f800000),
    (0x004d34d4, 0x3f800000),
    (0x004d34d8, 0x3f800000),
    (0x004d34dc, 0x3f800000),
    (0x004d34e0, 0x3f800000),
    (0x004d34e4, 0x00000000),
    (0x004d34e8, 0x00000000),
    (0x004d34ec, 0x00000000),
    (0x004d34f0, 0x3f800000),
    (0x004d34f4, 0x00000000),
    (0x004d34f8, 0x00000000),
    (0x004d34fc, 0x00000000),
    (0x004d3500, 0x3f800000),
    (0x004d3504, 0x3f800000),
    (0x004d3508, 0x3f800000),
    (0x004d350c, 0x3f800000),
    (0x004d3510, 0x3f800000),
    (0x004d3514, 0x3f000000),
    (0x004d3518, 0x3f800000),
    (0x004d351c, 0x3f000000),
    (0x004d3520, 0x3f800000),
    (0x004d3524, 0x3f000000),
    (0x004d3528, 0x3f800000),
    (0x004d352c, 0x3f000000),
    (0x004d3530, 0x3f800000),
    (0x004d3534, 0x3f000000),
    (0x004d3538, 0x3f800000),
    (0x004d353c, 0x3f000000),
    (0x004d3540, 0x3f800000),
    (0x004d3550, 0x3f800000),
    (0x004d3554, 0x3f800000),
    (0x004d355c, 0x00000000),
    (0x004d356c, 0x00000000),
    (0x004d3570, 0x3f800000),
    (0x004d3574, 0x3f800000),
    (0x004d3578, 0x3f800000),
    (0x004d357c, 0x3f800000),
    (0x004d3580, 0x3f800000),
    (0x004d3584, 0x3f800000),
    (0x004d358c, 0x00000000),
    (0x004d3590, 0x3f800000),
    (0x004d359c, 0x00000000),
    (0x004d35a0, 0x3f800000),
    (0x004d35b0, 0x3f800000),
    (0x004d35bc, 0x3f800000),
    (0x004d35c0, 0x3f800000),
    (0x004d35c8, 0x3f800000),
    (0x004d35d0, 0x3f800000),
    (0x004d35d4, 0x3f800000),
    (0x004d35d8, 0x3f800000),
    (0x004d35dc, 0x3f800000),
    (0x004d35e0, 0x3f800000),
    (0x004d35e4, 0x3f800000),
    (0x004d35e8, 0x3f800000),
    (0x004d35ec, 0x3f800000),
    (0x004d35f0, 0x3f800000),
    (0x004d35fc, 0x00000000),
    (0x004d3600, 0x3f800000),
    (0x004d3604, 0x3f800000),
    (0x004d3608, 0x3f800000),
    (0x004d360c, 0x3f800000),
    (0x004d3610, 0x3f800000),
    (0x004d3618, 0x3f800000),
    (0x004d361c, 0x00000000),
    (0x004d3620, 0x3f800000),
    (0x004d3624, 0x3f800000),
    (0x004d3628, 0x3f800000),
    (0x004d362c, 0x3f800000),
    (0x004d3630, 0x3f800000),
    (0x004d3634, 0x3f800000),
    (0x004d3638, 0x00000000),
    (0x004d363c, 0x00000000),
    (0x004d3644, 0x00000000),
    (0x004d3648, 0x00000000),
    (0x004d364c, 0x00000000),
    (0x004d3650, 0x3f800000),
    (0x004d3660, 0x3f800000),
    (0x004d3668, 0x3f800000),
    (0x004d3670, 0x3f800000),
    (0x004d3674, 0x3f800000),
    (0x004d367c, 0x00000000),
    (0x004d3680, 0x3f800000),
    (0x004d3688, 0x3f800000),
    (0x004d3690, 0x3f800000),
    (0x004d3694, 0x3f800000),
    (0x004d3698, 0x3f800000),
    (0x004d369c, 0x3f800000),
    (0x004d36a0, 0x3f800000),
    (0x004d36a8, 0x3f800000),
    (0x004d36b0, 0x3f800000),
    (0x004d36b4, 0x3f800000),
    (0x004d36b8, 0x00000000),
    (0x004d36bc, 0x00000000),
    (0x004d36c0, 0x3f800000),
    (0x004d36c4, 0x3f800000),
    (0x004d36c8, 0x00000000),
    (0x004d36cc, 0x00000000),
    (0x004d36d0, 0x3f800000),
    (0x004d36d4, 0x3f800000),
    (0x004d36d8, 0x00000000),
    (0x004d36dc, 0x00000000),
    (0x004d36e0, 0x3f800000),
    (0x004d36e8, 0x3f800000),
    (0x004d36f0, 0x3f800000),
    (0x004d36f4, 0x3f800000),
    (0x004d3700, 0x3f800000),
    (0x004d3704, 0x3f800000),
    (0x004d370c, 0x00000000),
    (0x004d3710, 0x3f800000),
    (0x004d371c, 0x00000000),
    (0x004d3720, 0x3f800000),
    (0x004d372c, 0x00000000),
    (0x004d3730, 0x3f800000),
    (0x004d3740, 0x3f800000),
    (0x004d3750, 0x3f800000),
    (0x004d3754, 0x00000000),
    (0x004d3758, 0x3f800000),
    (0x004d375c, 0x00000000),
    (0x004d3760, 0x3f800000),
    (0x004d3764, 0x3f800000),
    (0x004d3768, 0x00000000),
    (0x004d376c, 0x00000000),
];

// --- Helpers. -----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Functions. ---------------------------------------------------------------------------------

/// `void Replay_StaticInitDestroy(construct, priority)` (0x2718e8): the static constructor
/// half, run for a non-zero `construct` and priority `0xffff` (the destructor half is empty).
/// Writes the replay's static vector constants (some copied bit for bit from the constant pool
/// at `gp - 0x48..`) and the table of byte pairs at `gp + 0x2078`.
pub fn replay_static_init_destroy(c: &mut Cpu, construct: u32, priority: u32) {
    if priority != STATIC_INIT_PRIORITY || construct == 0 {
        return;
    }
    for (dst, gp_offset) in POOL_COPIES {
        let word = rd32(c, GP_VALUE.wrapping_add(gp_offset as u32));
        wr32(c, dst, word);
    }
    for (dst, word) in CONST_WORDS {
        wr32(c, dst, word);
    }
    wr32(c, GP_VALUE.wrapping_add(PAIR_TABLE_HEAD), 0);
    wr32(c, GP_VALUE.wrapping_add(PAIR_TABLE_HEAD + 4), 0);
    for k in 0..PAIR_ENTRIES {
        let at = GP_VALUE.wrapping_add(PAIR_TABLE + PAIR_STRIDE * k);
        wr32(c, at, k * 0x101);
    }
}

/// `void Replay_GlobalCtors()` (0x2722c0): `Replay_StaticInitDestroy(1, 0xffff)`.
pub fn replay_global_ctors(c: &mut Cpu) -> R<()> {
    call_static_init_destroy(c, 1, STATIC_INIT_PRIORITY)?;
    Ok(())
}

/// `InSeq_HeapDelete_Thunk(p)` / `InSeq_HeapDelete_Thunk2(p)` (0x272530, 0x272550): tail calls of
/// `InSeq_HeapDelete` with the caller's argument registers.
pub fn insseq_heap_delete_thunk(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, INSEQ_HEAP_DELETE, a)
}

/// The head of the used list (`cInSeq::mpScriptUsed`).
fn used_head(c: &mut Cpu, this: u32) -> u32 {
    read_in_seq(c, this, |s| s.script_used)
}

/// A pool node's player id and next node.
fn node_links(c: &mut Cpu, node: u32) -> (u32, u32) {
    read_script_main_node(c, node, |n| (n.index as u32, n.next))
}

/// `void InSeq_FreeAll(self)` (0x272a50, `cInSeq::RecycleAll`): `InSeq_FreeSequence(self, id)`
/// for every node of the used list. The next pointer is read before the call.
pub fn insseq_free_all(c: &mut Cpu, this: u32) -> R<()> {
    let mut node = used_head(c, this);
    while node != 0 {
        let (sequence, next) = node_links(c, node);
        crate::replaycache::call_free_sequence(c, this, sequence)?;
        node = next;
    }
    Ok(())
}

/// `void InSeq_PlayAll(self, arg)` (0x272b00): `InSeq_Play(self, id, arg)` for every node of
/// the used list (the next pointer is read after the call).
pub fn insseq_play_all(c: &mut Cpu, this: u32, play_arg: u32) -> R<()> {
    let mut node = used_head(c, this);
    while node != 0 {
        let (sequence, _) = node_links(c, node);
        crate::replaycache::call_in_seq_play(c, this, sequence, play_arg)?;
        node = node_links(c, node).1;
    }
    Ok(())
}

/// The loop of `InSeq_StopAll`, `InSeq_PauseAll` and `InSeq_ResumeAll`: `callee(self, id)` for
/// every node of the used list (the next pointer is read after the call).
fn insseq_each_channel(c: &mut Cpu, this: u32, callee: u32) -> R<()> {
    let mut node = used_head(c, this);
    while node != 0 {
        let (sequence, _) = node_links(c, node);
        gcall(c, callee, [this, sequence])?;
        node = node_links(c, node).1;
    }
    Ok(())
}

/// `void InSeq_StopAll(self)` (0x272b80).
pub fn insseq_stop_all(c: &mut Cpu, this: u32) -> R<()> {
    insseq_each_channel(c, this, INSEQ_STOP)
}

/// `void InSeq_PauseAll(self)` (0x272bf8).
pub fn insseq_pause_all(c: &mut Cpu, this: u32) -> R<()> {
    insseq_each_channel(c, this, INSEQ_PAUSE)
}

/// `void InSeq_ResumeAll(self)` (0x272c70).
pub fn insseq_resume_all(c: &mut Cpu, this: u32) -> R<()> {
    insseq_each_channel(c, this, INSEQ_RESUME)
}

/// `InSeq_Pause(self, id)` (0x272bd0): pauses the instance of channel `id`. Returns what
/// `InSeq_InstancePause` answered (the compiled body leaves it in `v0`).
pub fn insseq_pause(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    let instance = gcall(c, INSEQ_GET_INSTANCE, [this, id])?;
    crate::replaycache::call_a5_instance_pause(c, instance)
}

/// `InSeq_Resume(self, id)` (0x272c48): resumes the instance of channel `id`.
pub fn insseq_resume(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    let instance = gcall(c, INSEQ_GET_INSTANCE, [this, id])?;
    crate::replaycache::call_a5_instance_resume(c, instance)
}

/// `InSeq_GetInstanceData(self, id)` (0x272ce0): tail call of `InSeq_InstanceGetData` with the
/// caller's registers.
pub fn insseq_get_instance_data(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, INSEQ_INSTANCE_GET_DATA, a)
}

/// `InSeq_GetInstanceOwner(self, id)` (0x272d00): tail call of `InSeq_InstanceGetOwner`.
pub fn insseq_get_instance_owner(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, INSEQ_INSTANCE_GET_OWNER, a)
}

/// `InSeq_GetSeqChannelCount(self)` (0x272d20): tail call of `InSeq_GetChannelCount`.
pub fn insseq_get_channel_count(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, INSEQ_GET_CHANNEL_COUNT, a)
}

/// `InSeq_GetChannelBlockField4(self, id)` (0x272d40): the field-4 word of the block
/// `InSeq_FindChannelData(self, id)` finds.
pub fn insseq_get_channel_block_field4(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    let block = crate::replaycache_8::call_find_channel_data(c, this, id)?;
    call_block_get_field4(c, block)
}

/// `void* InSeq_GetBlockPayload(seq, index)` (0x274318): the payload of block `index` of a
/// replay sequence: the header is at `seq + word at (seq + 4 * index + 8)`; a header whose
/// 16-bit kind is below 9 has no payload (0), any other gives `header + 8`.
pub fn in_seq_get_block_payload(c: &mut Cpu, seq: u32, index: u32) -> u32 {
    let entry = seq.wrapping_add(index << 2);
    let offset = rd32(c, entry.wrapping_add(BLOCK_ENTRY_OFFSET));
    let header = seq.wrapping_add(offset);
    let kind = c.lhu(header) as u32;
    if kind < BLOCK_MIN_PAYLOAD_KIND {
        0
    } else {
        header.wrapping_add(BLOCK_PAYLOAD)
    }
}

/// `InSeq_BlockGetField4(block)` (0x274398): the word at `+4` of a sequence block.
pub fn in_seq_block_get_field4(c: &mut Cpu, block: u32) -> u32 {
    rd32(c, block.wrapping_add(BLOCK_FIELD4))
}

/// `InSeq_BlockGetSize(block)` (0x2743c0): the size word at `+0` of a sequence block.
pub fn in_seq_block_get_size(c: &mut Cpu, block: u32) -> u32 {
    rd32(c, block)
}

/// `cScriptPlayerMain::~cScriptPlayerMain(this, flags)` (0x274578): releases the instance, then
/// frees `this` with `operator delete` when bit 0 of `flags` is set.
pub fn in_seq_instance_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    crate::replaycache_6::call_instance_release(c, this)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `InSeq_InstanceSetSpeed(this, speed)` (0x274808, `cScriptPlayerMain::SetPlaySpeed`): the
/// speed (the float in `f12`) into the player's `mPlaySpeed`, bit for bit.
pub fn in_seq_instance_set_speed(c: &mut Cpu, this: u32, speed: f32) {
    with_script_player(c, this, |p| p.play_speed = speed);
}

// --- Register adapters. -------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! adapter {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<u32> = $call;
            done($c, ra, r);
        }
    };
}

/// An adapter for a function with no result that makes calls.
macro_rules! adapter_void {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<()> = $call;
            if r.is_ok() {
                $c.g[RA][0] = ra;
                $c.pc = ra as u32;
            }
        }
    };
}

macro_rules! leaf_void {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            $call;
            ret($c);
        }
    };
}

/// The four argument registers.
fn args4(c: &mut Cpu) -> [u32; 4] {
    [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)]
}

leaf_void!(a_static_init_destroy, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_static_init_destroy(c, a, b)
});
fn a_global_ctors(c: &mut Cpu) {
    adapt(c, e_global_ctors)
}

fn e_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    replay_global_ctors(c)?;
    Ok(Out::VOID)
}

adapter!(a_heap_delete_thunk, |c| {
    let a = args4(c);
    insseq_heap_delete_thunk(c, a)
});
adapter_void!(a_free_all, |c| {
    let a = arg(c, 0);
    insseq_free_all(c, a)
});
adapter_void!(a_play_all, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    insseq_play_all(c, a, b)
});
adapter_void!(a_stop_all, |c| {
    let a = arg(c, 0);
    insseq_stop_all(c, a)
});
adapter!(a_pause, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    insseq_pause(c, a, b)
});
adapter_void!(a_pause_all, |c| {
    let a = arg(c, 0);
    insseq_pause_all(c, a)
});
adapter!(a_resume, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    insseq_resume(c, a, b)
});
adapter_void!(a_resume_all, |c| {
    let a = arg(c, 0);
    insseq_resume_all(c, a)
});
adapter!(a_get_instance_data, |c| {
    let a = args4(c);
    insseq_get_instance_data(c, a)
});
adapter!(a_get_instance_owner, |c| {
    let a = args4(c);
    insseq_get_instance_owner(c, a)
});
adapter!(a_get_channel_count, |c| {
    let a = args4(c);
    insseq_get_channel_count(c, a)
});
adapter!(a_get_channel_block_field4, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    insseq_get_channel_block_field4(c, a, b)
});
fn a_get_block_payload(c: &mut Cpu) {
    adapt(c, e_get_block_payload)
}

fn e_get_block_payload(c: &mut Cpu, a: &Args) -> Done {
    let v: u32 = {
        let (a, b) = (a.w(0), a.w(1));
        in_seq_get_block_payload(c, a, b)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_block_get_field4(c: &mut Cpu) {
    adapt(c, e_block_get_field4)
}

fn e_block_get_field4(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_block_get_field4(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_block_get_size(c: &mut Cpu) {
    adapt(c, e_block_get_size)
}

fn e_block_get_size(c: &mut Cpu, args: &Args) -> Done {
    let v: u32 = {
        let a = args.w(0);
        in_seq_block_get_size(c, a)
    };
    set_ret(c, v);
    Ok(Out::VOID)
}

adapter_void!(a_instance_dtor, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    in_seq_instance_dtor(c, a, b)
});
leaf_void!(a_instance_set_speed, |c| {
    let a = arg(c, 0);
    let speed = f32::from_bits(crate::abi::farg(c, 0).0);
    in_seq_instance_set_speed(c, a, speed)
});

/// The replacements of this unit: (address, adapter, name).
/// Replay_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002718e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_static_init_destroy)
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
        {
            let (a, b) = (x0, x1);
            replay_static_init_destroy(c, a, b)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_PauseAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pause_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272bf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pause_all)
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
        let r: R<()> = {
            let a = x0;
            insseq_pause_all(c, a)
        };
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ResumeAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_resume_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272c70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_resume_all)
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
        let r: R<()> = {
            let a = x0;
            insseq_resume_all(c, a)
        };
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_BlockGetField4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_block_get_field4(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_block_get_field4)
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
        let v: u32 = {
            let a = x0;
            in_seq_block_get_field4(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_BlockGetSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_block_get_size(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002743c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_block_get_size)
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
        let v: u32 = {
            let a = x0;
            in_seq_block_get_size(c, a)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_GetBlockPayload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_block_payload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_block_payload)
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
        let v: u32 = {
            let (a, b) = (x0, x1);
            in_seq_get_block_payload(c, a, b)
        };
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_InstanceSetSpeed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_set_speed(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00274808;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_set_speed)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        {
            let a = x0;
            let speed = f32::from_bits(ssx3_game_base::ps2f::FpuF32(f0).0);
            in_seq_instance_set_speed(c, a, speed)
        };
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0027_18e8,
        a_static_init_destroy,
        "Replay_StaticInitDestroy",
    ),
    (0x0027_22c0, a_global_ctors, "Replay_GlobalCtors"),
    (0x0027_2530, a_heap_delete_thunk, "InSeq_HeapDelete_Thunk"),
    (0x0027_2550, a_heap_delete_thunk, "InSeq_HeapDelete_Thunk2"),
    (0x0027_2a50, a_free_all, "InSeq_FreeAll"),
    (0x0027_2b00, a_play_all, "InSeq_PlayAll"),
    (0x0027_2b80, a_stop_all, "InSeq_StopAll"),
    (0x0027_2bd0, a_pause, "InSeq_Pause"),
    (0x0027_2bf8, a_pause_all, "InSeq_PauseAll"),
    (0x0027_2c48, a_resume, "InSeq_Resume"),
    (0x0027_2c70, a_resume_all, "InSeq_ResumeAll"),
    (0x0027_2ce0, a_get_instance_data, "InSeq_GetInstanceData"),
    (0x0027_2d00, a_get_instance_owner, "InSeq_GetInstanceOwner"),
    (0x0027_2d20, a_get_channel_count, "InSeq_GetSeqChannelCount"),
    (
        0x0027_2d40,
        a_get_channel_block_field4,
        "InSeq_GetChannelBlockField4",
    ),
    (0x0027_4318, a_get_block_payload, "InSeq_GetBlockPayload"),
    (0x0027_4398, a_block_get_field4, "InSeq_BlockGetField4"),
    (0x0027_43c0, a_block_get_size, "InSeq_BlockGetSize"),
    (0x0027_4578, a_instance_dtor, "InSeq_Instance_dtor"),
    (0x0027_4808, a_instance_set_speed, "InSeq_InstanceSetSpeed"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{InSeq, NODE_PLAYER, ScriptMainNode};

    const SEEDS: u32 = 100;
    /// Gate, call counter and where the wrappers store `v0` (this file's own words).
    const GATE: u32 = DATA + 0x7f10;
    const MAGIC: u32 = 0x7c0d_e5a1;
    const COUNTER: u32 = DATA + 0x7f14;
    const RES: u32 = DATA + 0x7f18;

    const THIS: u32 = DATA + 0x1000;
    const NODES: u32 = DATA + 0x2000;
    // The `cInSeq` used list and the pool node layout.
    const SEQ_CHANNELS: u32 = 0x1c;
    const NODE_SEQUENCE: u32 = 0x4;
    const NODE_NEXT: u32 = 0x50;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            put32(c, at + 4 * w, r.next_u32());
        }
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x7c00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). ---------------------------------------------------------

    /// Answer from the call index, the target and the first argument only; the argument
    /// registers a callee may clobber are zeroed, so stale values never differ between the old
    /// frame and the typed one.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ (c.g[A0][0] as u32 as u64));
        c.g[V0][0] = sx(DATA + 0x10000 + (h as u32 & 0x3fff0));
        for r in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_static_init, PV_STATIC_INIT, REPLAY_STATIC_INIT_DESTROY, ssx3_ee::s07::OVERRIDE_002718E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_heap_delete, PV_HEAP_DELETE, INSEQ_HEAP_DELETE, ssx3_ee::s07::OVERRIDE_002724E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free_sequence, PV_FREE_SEQUENCE, INSEQ_FREE_SEQUENCE, ssx3_ee::s07::OVERRIDE_002729A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_play, PV_PLAY, INSEQ_PLAY, ssx3_ee::s07::OVERRIDE_00272AD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop, PV_STOP, INSEQ_STOP, ssx3_ee::s07::OVERRIDE_00272B58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pause, PV_PAUSE, INSEQ_PAUSE, ssx3_ee::s07::OVERRIDE_00272BD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_resume, PV_RESUME, INSEQ_RESUME, ssx3_ee::s07::OVERRIDE_00272C48, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance, PV_GET_INSTANCE, INSEQ_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_00272CC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_block_field4, PV_BLOCK_FIELD4, INSEQ_BLOCK_GET_FIELD4, ssx3_ee::s07::OVERRIDE_00274398, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_release, PV_RELEASE, INSEQ_INSTANCE_RELEASE, ssx3_ee::s07::OVERRIDE_002746F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inst_pause, PV_INST_PAUSE, INSEQ_INSTANCE_PAUSE, ssx3_ee::s07::OVERRIDE_002749E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inst_resume, PV_INST_RESUME, INSEQ_INSTANCE_RESUME, ssx3_ee::s07::OVERRIDE_00274A08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inst_data, PV_INST_DATA, INSEQ_INSTANCE_GET_DATA, ssx3_ee::s07::OVERRIDE_00274C58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inst_owner, PV_INST_OWNER, INSEQ_INSTANCE_GET_OWNER, ssx3_ee::s07::OVERRIDE_00274C60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_channel_count, PV_CHANNEL_COUNT, INSEQ_GET_CHANNEL_COUNT, ssx3_ee::s07::OVERRIDE_00274C68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_channel, PV_FIND_CHANNEL, INSEQ_FIND_CHANNEL_DATA, ssx3_ee::s07::OVERRIDE_00274D90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, OPERATOR_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// A used list of `len` nodes (0 to 4) at `THIS + 0x1c`, each with a random id at `+4` and
    /// the next at `+0x50`; on odd `seed / 5` the `InSeq` and its nodes are typed (stale blocks).
    fn channels(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let len = seed % 5;
        fill(c, r, THIS, 0x20);
        let mut next = 0;
        for i in (0..len).rev() {
            let node = NODES + 0x100 * i;
            fill(c, r, node, 0x30);
            put32(c, node + NODE_SEQUENCE, r.next_u32() | 1);
            put32(c, node + NODE_NEXT, next);
            next = node;
        }
        put32(c, THIS + SEQ_CHANNELS, next);
        if (seed / 5) % 2 == 1 {
            adopt_stale::<InSeq>(c, THIS);
            for i in 0..len {
                adopt_stale::<ScriptMainNode>(c, NODES + 0x100 * i);
            }
        }
    }

    // --- Tests. ----------------------------------------------------------------------------------

    /// Every branch: the constructor half (construct non-zero, priority 0xffff), no construct,
    /// another priority. The pool words and the static destinations hold random data, so the
    /// copies, the constants and the pair table are all compared.
    #[test]
    fn replay_static_init_destroy_boundary() {
        run(a_static_init_destroy, 0x0027_18e8, 60, &|c, r, seed| {
            fill(c, r, GP_VALUE - 0x4920, 0x50);
            fill(c, r, 0x004d_33f0, 0x100);
            fill(c, r, GP_VALUE + 0x2070, 0x20);
            let (construct, priority) = match seed % 5 {
                0 | 1 => (1, 0xffff),
                2 => (0, 0xffff),
                3 => (1, pick(r, &[0, 0xfffe, 0x1_ffff])),
                _ => (pick(r, &[2, 0x8000_0000]), 0xffff),
            };
            args(c, &[construct, priority]);
        });
    }

    #[test]
    fn replay_global_ctors_boundary() {
        run(a_global_ctors, 0x0027_22c0, 4, &|c, _, _| {
            arm(c);
            args(c, &[]);
        });
    }

    /// The thunks pass all four argument registers on and answer the callee's result.
    #[test]
    fn insseq_heap_delete_thunk_boundary() {
        store_v0!(t, a_heap_delete_thunk);
        run(t, 0x0027_2530, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_heap_delete_thunk2_boundary() {
        store_v0!(t, a_heap_delete_thunk);
        run(t, 0x0027_2550, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Lists of 0 to 4 nodes (empty list, one node, several).
    #[test]
    fn insseq_free_all_boundary() {
        run(a_free_all, 0x0027_2a50, SEEDS, &|c, r, seed| {
            arm(c);
            channels(c, r, seed);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn insseq_play_all_boundary() {
        run(a_play_all, 0x0027_2b00, SEEDS, &|c, r, seed| {
            arm(c);
            channels(c, r, seed);
            let p = r.next_u32();
            args(c, &[THIS, p]);
        });
    }

    #[test]
    fn insseq_stop_all_boundary() {
        run(a_stop_all, 0x0027_2b80, SEEDS, &|c, r, seed| {
            arm(c);
            channels(c, r, seed);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn insseq_pause_all_boundary() {
        run(a_pause_all, 0x0027_2bf8, SEEDS, &|c, r, seed| {
            arm(c);
            channels(c, r, seed);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn insseq_resume_all_boundary() {
        run(a_resume_all, 0x0027_2c70, SEEDS, &|c, r, seed| {
            arm(c);
            channels(c, r, seed);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn insseq_pause_boundary() {
        store_v0!(t, a_pause);
        run(t, 0x0027_2bd0, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_resume_boundary() {
        store_v0!(t, a_resume);
        run(t, 0x0027_2c48, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_get_instance_data_boundary() {
        store_v0!(t, a_get_instance_data);
        run(t, 0x0027_2ce0, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_get_instance_owner_boundary() {
        store_v0!(t, a_get_instance_owner);
        run(t, 0x0027_2d00, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_get_channel_count_boundary() {
        store_v0!(t, a_get_channel_count);
        run(t, 0x0027_2d20, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    #[test]
    fn insseq_get_channel_block_field4_boundary() {
        store_v0!(t, a_get_channel_block_field4);
        run(t, 0x0027_2d40, SEEDS, &|c, r, _| {
            arm(c);
            args(c, &[r.next_u32(), r.next_u32()]);
        });
    }

    /// The header kind below 9 (no payload), exactly 9, above, and the maximum; the index
    /// small and large (the entry offset wraps).
    #[test]
    fn in_seq_get_block_payload_boundary() {
        store_v0!(t, a_get_block_payload);
        run(t, 0x0027_4318, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x80);
            let index = pick(r, &[0, 1, 2, 3, 0x4000_0000]);
            let offset = pick(r, &[0x40, 0x44, 0x80, 0xffff_ffc0]);
            let entry = THIS.wrapping_add(index << 2);
            put32(c, entry.wrapping_add(BLOCK_ENTRY_OFFSET), offset);
            let kind = pick(r, &[0, 1, 8, 9, 10, 0xffff]);
            c.bus.write16(THIS.wrapping_add(offset), kind as u16);
            args(c, &[THIS, index]);
        });
    }

    #[test]
    fn in_seq_block_get_field4_boundary() {
        store_v0!(t, a_block_get_field4);
        run(t, 0x0027_4398, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn in_seq_block_get_size_boundary() {
        store_v0!(t, a_block_get_size);
        run(t, 0x0027_43c0, SEEDS, &|c, r, _| {
            fill(c, r, THIS, 0x10);
            args(c, &[THIS]);
        });
    }

    /// Flags with bit 0 clear (release only) and set (release, then delete), and other bits.
    #[test]
    fn in_seq_instance_dtor_boundary() {
        run(a_instance_dtor, 0x0027_4578, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, THIS, 0x20);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_fffe, 0xffff_ffff]);
            args(c, &[THIS, flags]);
        });
    }

    /// Random speed bit patterns, NaNs included; the player's node typed (stale) on odd seeds.
    #[test]
    fn in_seq_instance_set_speed_boundary() {
        run(a_instance_set_speed, 0x0027_4808, SEEDS, &|c, r, seed| {
            fill(c, r, THIS, 0x20);
            let word = r.next_u32();
            c.f[12] = pick(r, &[0, 0x3f80_0000, 0x7fc0_0001, 0xff80_0000, word]);
            args(c, &[THIS]);
            if seed % 2 == 1 {
                adopt_stale::<ScriptMainNode>(c, THIS - NODE_PLAYER);
            }
        });
    }
}

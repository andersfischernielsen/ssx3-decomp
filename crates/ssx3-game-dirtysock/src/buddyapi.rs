//! `buddyapi` (dirtysock, buddy API core), native (`docs/plans/single-loop.md`, cluster n21,
//! list `list-n21-dirtysock-buddyapi-1`): product lookup, debug packet printing and packet
//! sending, user-name stripping, state/pending-op setup, and the buddy object's
//! create/destroy/config.
//!
//! The `BuddyApi` object and the game's read-only tables stay in guest RAM at their real
//! addresses and layouts, accessed through the named offsets below. Calls to every other
//! function stay `gcall`/`gcall_full` by address (same-unit calls included) so the call logs
//! match the old bodies'. `DebugPacket` lays out the three stack words of the ninth..eleventh
//! varargs for `DebugPrintf` in a scratch frame of the old size (`0x50`), and `SendPacket` /
//! `SetState` build their packet / event records in the old frame sizes (`0x50` / `0x20`);
//! these are typed-code-filled outgoing records lent to one call.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed across calls):
//!
//! - `BuddyApi_DebugPrintf` (0x003efed0): the legacy `vsprintf` (0x4186c8) writes its formatted
//!   text into the private `0x1090`-byte frame at `sp+0`; the typed body would also build the
//!   varargs save area there and pass that same buffer to the debug hook callback at
//!   `self+0x508`.
//! - `BuddyApi_DispatchMessage` (0x003f0198): the `0x800`-byte tags copy at `sp+0` is written by
//!   legacy `TagFieldStrnzcpy`/`TagFieldDelete`/`TagFieldSetString` and passed across the tag
//!   calls; the `0x100`-byte user buffer at `sp+0x800` is written by legacy `TagFieldGetString`
//!   and handed to `strchr`; the message's `data` points at that private copy for the callback.
//! - `BuddyApi_ParsePresence` (0x003f02d0): the `0x100`-byte text buffer at `sp+0x10` is written
//!   by legacy `TagFieldGetString` and passed across `TagFieldFind`/`TagFieldGetString` calls;
//!   the presence/status records are parsed across the dispatcher heads.
//! - `BuddyApi_SendPresence` (0x003f0568): the `0x200`-byte packet record at `sp+0` is built by
//!   legacy `TagFieldStrnzcpy`/`TagFieldSetString` and passed across calls to `SendPacket`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the outgoing records/stack arguments the callees read), event delivery in the
//! loops (the 60 Hz boundary fixtures never make an event due), stale argument registers for
//! callees that ignore them, and the dead `v0` leftovers of void functions apart from the two
//! values the old epilogues leave live (`SetState`'s no-callback `0x636f0000` and
//! `SetPendingOp`'s new op id). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
const BUDDY_API_DEBUG_PRINTF: u32 = 0x003e_fed0;
const BUDDY_API_DEBUG_PACKET: u32 = 0x003e_ff40;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_ARIES_CREATE: u32 = 0x003f_5478;
const PROTO_ARIES_DESTROY: u32 = 0x003f_55b8;
const BUDDY_API_DISCONNECT: u32 = 0x003f_0b50;
const BUDDY_API_FLUSH_ROSTER: u32 = 0x003f_0be0;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;
const STRCHR: u32 = 0x0041_6404;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// The product table (0xc-byte entries: id, s16 code, name pointer; id 0 terminates).
const BUDDY_PRODUCT_TABLE: u32 = 0x0045_12d8;
const PRODUCT_ENTRY_SIZE: u32 = 0x0c;
const PRODUCT_ENTRY_CODE: u32 = 0x4;
const PRODUCT_ENTRY_NAME: u32 = 0x8;

/// The three pending-op code words (`addu`, `delu`, `send`).
const BUDDY_OP_CODES: u32 = 0x0045_12b0;

/// Debug format strings.
const BUDDY_FMT_PACKET_HEADER: u32 = 0x0049_6b58;
const BUDDY_FMT_NULL_DATA: u32 = 0x0049_6b70;
const BUDDY_FMT_BINARY_DATA: u32 = 0x0049_6b80;
const BUDDY_FMT_LONG_DATA: u32 = 0x0049_6b90;
const BUDDY_FMT_LINE: u32 = 0x004a_4ad0;
const BUDDY_FMT_SEND: u32 = 0x004a_4ad8;

/// Four-char codes.
const BUDDY_CODE_NONE: u32 = 0x2d2d_2d2d;
const BUDDY_KIND_EVENT: u32 = 0x2a2a_2a2a;
const BUDDY_EVENT_CONN: u32 = 0x636f_6e6e;
const BUDDY_CODE_DISC: u32 = 0x6469_7363;
const BUDDY_CODE_DISCONNECTED: u32 = 0xfefe_fefe;

/// `BuddyApi` fields (`0x50c` bytes).
const BUDDY_LOOKUP: u32 = 0x0;
const BUDDY_ARIES: u32 = 0x4;
const BUDDY_STATE: u32 = 0x8;
const BUDDY_OP_COUNTER: u32 = 0x14;
const BUDDY_ACCEPT_DOTTED: u32 = 0x18;
const BUDDY_PRODUCT: u32 = 0x1c;
const BUDDY_PRES: u32 = 0x2c8;
const BUDDY_CODE_COUNT: u32 = 0x308;
const BUDDY_CODES: u32 = 0x30c;
const BUDDY_PRODUCT_NAME: u32 = 0x314;
const BUDDY_VERSION: u32 = 0x354;
const BUDDY_STATE_ARG: u32 = 0x4c0;
const BUDDY_STATE_FN: u32 = 0x4c4;
const BUDDY_OPS: u32 = 0x4c8;
const BUDDY_OP_SIZE: u32 = 0x14;
const BUDDY_OP_ID: u32 = 0x4;
const BUDDY_OP_DEADLINE: u32 = 0x8;
const BUDDY_OP_ARG: u32 = 0xc;
const BUDDY_OP_FN: u32 = 0x10;
const BUDDY_DEBUG_FN: u32 = 0x508;
const BUDDY_SIZE: u32 = 0x50c;
const BUDDY_STRING_SIZE: u32 = 0x40;
const BUDDY_ARIES_BUFFER: u32 = 0x8000;
const BUDDY_FIRST_OP: u32 = 100;
const BUDDY_MS_PER_SECOND: u32 = 1000;

/// The lookup object's release function pointer.
const BUDDY_LOOKUP_RELEASE: u32 = 0xc;

/// Packet/message/event record fields.
const BUDDY_PACKET_TYPE: u32 = 0x0;
const BUDDY_PACKET_KIND: u32 = 0x4;
const BUDDY_PACKET_CODE: u32 = 0x8;
const BUDDY_PACKET_DATA: u32 = 0xc;

/// Loop back-edge heads.
const BUDDY_LOOKUP_ENTRY_HEAD: u32 = 0x003e_fe58;
const BUDDY_LOOKUP_CODE_HEAD: u32 = 0x003e_fe78;
const BUDDY_DEBUG_PACKET_SCAN_HEAD: u32 = 0x003f_0010;
const BUDDY_CONFIG_CODE_HEAD: u32 = 0x003f_0860;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `f` with eight whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return the
/// low word of `v0`, for callees that read whole-register lanes.
fn gcall_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u32> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

// --- BuddyApi_LookupProduct. -------------------------------------------------------------------

/// `int BuddyApi_LookupProduct(BuddyApi* self, u32 product, const s16* codes, int count,
/// char* name, int size)` (0x3efe20): scan the product table for `product`, then its codes for
/// the first one of `codes`; copy the entry's name into `name` through `TagFieldStrnzcpy` and
/// return the matched code (0 when none). `product`, `count`, and the forwarded `name`/`size`
/// lanes are whole 64-bit registers in the old body.
pub fn buddy_api_lookup_product(
    c: &mut Cpu,
    product: u64,
    codes: u32,
    count: u64,
    name: u64,
    size: u64,
) -> R<u64> {
    let mut entry = BUDDY_PRODUCT_TABLE;
    let mut name_slot = BUDDY_PRODUCT_TABLE.wrapping_add(PRODUCT_ENTRY_NAME);
    let mut id = c.lw(entry);
    if id == 0 {
        return Ok(0);
    }
    loop {
        if id == product && (count as i64) > 0 {
            let mut tested: i64 = 0;
            let mut code_ptr = codes;
            loop {
                let wanted = c.lh(code_ptr) as i64;
                let entry_code = c.lh(entry.wrapping_add(PRODUCT_ENTRY_CODE)) as i64;
                tested = sx((tested as u32).wrapping_add(1)) as i64;
                if wanted != entry_code {
                    let more = tested < (count as i64);
                    code_ptr = sx(code_ptr.wrapping_add(2)) as u32;
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, BUDDY_LOOKUP_CODE_HEAD);
                    }
                    continue;
                }
                let name_ptr = c.lw(name_slot);
                gcall_full(c, TAG_FIELD_STRNZCPY, [name, size, name_ptr, 0, 0, 0, 0, 0])?;
                return Ok(c.lh(entry.wrapping_add(PRODUCT_ENTRY_CODE)));
            }
        }
        entry = sx(entry.wrapping_add(PRODUCT_ENTRY_SIZE)) as u32;
        name_slot = sx(name_slot.wrapping_add(PRODUCT_ENTRY_SIZE)) as u32;
        id = c.lw(entry);
        if id == 0 {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, BUDDY_LOOKUP_ENTRY_HEAD);
        }
    }
}

// --- BuddyApi_DebugPacket. ---------------------------------------------------------------------

/// `void BuddyApi_DebugPacket(BuddyApi* self, const char* prefix, const Packet* packet)`
/// (0x3eff40): print the packet's four-character kind/code header through `DebugPrintf` (nine
/// varargs, the last three on the stack) and then its data as text, or `[null data]`,
/// `[binary data]` or `[long data]` by the old byte classification.
pub fn buddy_api_debug_packet(c: &mut Cpu, self_: u32, prefix: u32, packet: u32) -> R<()> {
    with_stack(c, 0x50, |c, local| {
        let code_loaded = c.lw(packet.wrapping_add(BUDDY_PACKET_CODE));
        let data = c.lw(packet.wrapping_add(BUDDY_PACKET_DATA)) as u32;
        let kind_loaded = c.lw(packet.wrapping_add(BUDDY_PACKET_KIND));
        let mut code = if code_loaded == 0 {
            sx(BUDDY_CODE_NONE)
        } else {
            code_loaded
        };
        let mut kind = kind_loaded;
        if kind_loaded == u64::MAX {
            kind = sx(BUDDY_KIND_EVENT);
            if code == u64::MAX {
                code = sx(BUDDY_EVENT_CONN);
            } else if code == sx(BUDDY_CODE_DISCONNECTED) {
                code = sx(BUDDY_CODE_DISC);
            } else {
                code = sx(BUDDY_CODE_NONE);
            }
        }
        let kind_w = kind as u32;
        let code_w = code as u32;
        let a3 = ((kind_w as i32) >> 24) as u32;
        let t0 = ((kind_w as i32) >> 16) as u32;
        let t1 = ((kind_w as i32) >> 8) as u32;
        let t3 = ((code_w as i32) >> 24) as u32;
        c.sw(local, (((code_w as i32) >> 16) as u32) as u64);
        c.sw(
            local.wrapping_add(8),
            (((code_w as i32) >> 8) as u32) as u64,
        );
        c.sw(local.wrapping_add(0x10), code_w as u64);
        gcall(
            c,
            BUDDY_API_DEBUG_PRINTF,
            [
                self_,
                BUDDY_FMT_PACKET_HEADER,
                prefix,
                a3,
                t0,
                t1,
                kind_w,
                t3,
            ],
        )?;

        let first = c.lb(data) as i64;
        let mut count: u32 = 0;
        let mut binary: u32 = 0;
        if first != 0 && first < 127 {
            let mut at = data;
            let mut byte = first;
            loop {
                let mut next_at = false;
                if byte < 32 {
                    let b = c.lbu(at) as u32;
                    if b.wrapping_sub(9) < 2 {
                        at = at.wrapping_add(1);
                        next_at = true;
                    } else if byte != 13 {
                        binary = 1;
                        break;
                    }
                }
                if !next_at {
                    at = at.wrapping_add(1);
                }
                let next = c.lb(at) as i64;
                count = count.wrapping_add(1);
                if next == 0 {
                    break;
                }
                if next < 127 {
                    byte = next;
                    if event_due(c) {
                        deliver_event_here(c, BUDDY_DEBUG_PACKET_SCAN_HEAD);
                    }
                    continue;
                }
                break;
            }
        }
        if count == 0 {
            gcall(c, BUDDY_API_DEBUG_PRINTF, [self_, BUDDY_FMT_NULL_DATA])?;
        } else if binary != 0 {
            gcall(c, BUDDY_API_DEBUG_PRINTF, [self_, BUDDY_FMT_BINARY_DATA])?;
        } else if ((count as i32) as i64) < 513 {
            gcall(c, BUDDY_API_DEBUG_PRINTF, [self_, BUDDY_FMT_LINE, data])?;
        } else {
            gcall(c, BUDDY_API_DEBUG_PRINTF, [self_, BUDDY_FMT_LONG_DATA])?;
        }
        Ok(())
    })
}

// --- BuddyApi_SendPacket. ----------------------------------------------------------------------

/// `void BuddyApi_SendPacket(BuddyApi* self, u32 kind, const char* data)` (0x3f00d8): send the
/// data packet on the Aries connection (`ProtoAriesSend(aries, kind, 0, data, -1)`) and, when
/// the debug hook is set, print a packet record through `DebugPacket`.
pub fn buddy_api_send_packet(c: &mut Cpu, self_: u32, kind: u32, data: u32) -> R<()> {
    with_stack(c, 0x50, |c, local| {
        let aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
        gcall_full(
            c,
            PROTO_ARIES_SEND,
            [sx(aries), sx(kind), 0, sx(data), u64::MAX, 0, 0, 0],
        )?;
        let debug_fn = rd32(c, self_.wrapping_add(BUDDY_DEBUG_FN));
        if debug_fn != 0 {
            c.sw(local.wrapping_add(BUDDY_PACKET_KIND), kind as u64);
            c.sw(local.wrapping_add(BUDDY_PACKET_DATA), data as u64);
            c.sw(local.wrapping_add(BUDDY_PACKET_CODE), 0);
            c.sw(local.wrapping_add(BUDDY_PACKET_TYPE), 0);
            gcall(c, BUDDY_API_DEBUG_PACKET, [self_, BUDDY_FMT_SEND, local])?;
        }
        Ok(())
    })
}

// --- BuddyApi_StripUserName. -------------------------------------------------------------------

/// `void BuddyApi_StripUserName(char* name)` (0x3f0150): cut `name` at its first `@` and then
/// at its first `/` in place; the second `strchr` result stays in `v0`.
pub fn buddy_api_strip_user_name(c: &mut Cpu, name: u32) -> R<()> {
    let at = gcall(c, STRCHR, [name, b'@' as u32])?;
    if at != 0 {
        c.sb(at, 0);
    }
    let slash = gcall(c, STRCHR, [name, b'/' as u32])?;
    if slash != 0 {
        c.sb(slash, 0);
    }
    Ok(())
}

// --- BuddyApi_SetState. ------------------------------------------------------------------------

/// `void BuddyApi_SetState(BuddyApi* self, int state)` (0x3f0610): store the state and, when a
/// state callback is set, call it with a `{"conn", state, 0, 0}` event record on the stack
/// (`cb(self, &event, self->stateArg)`). On the no-callback path the old body leaves
/// `0x636f0000` in `v0`.
pub fn buddy_api_set_state(c: &mut Cpu, self_: u32, state: u32) -> R<()> {
    wr32(c, self_.wrapping_add(BUDDY_STATE), state);
    let callback = rd32(c, self_.wrapping_add(BUDDY_STATE_FN));
    if callback == 0 {
        c.g[V0][0] = 0x636f_0000;
        return Ok(());
    }
    with_stack(c, 0x20, |c, local| {
        c.sw(local.wrapping_add(BUDDY_PACKET_KIND), state as u64);
        c.sw(local.wrapping_add(BUDDY_PACKET_CODE), 0);
        c.sw(
            local.wrapping_add(BUDDY_PACKET_TYPE),
            BUDDY_EVENT_CONN as u64,
        );
        c.sw(local.wrapping_add(BUDDY_PACKET_DATA), 0);
        let state_arg = rd32(c, self_.wrapping_add(BUDDY_STATE_ARG));
        gcall(c, callback, [self_, local, state_arg])?;
        Ok(())
    })
}

// --- BuddyApi_SetPendingOp. --------------------------------------------------------------------

/// `void BuddyApi_SetPendingOp(BuddyApi* self, int op, void* callback, void* context,
/// int timeout)` (0x3f0658): fill op `op`'s slot with its code word, the incremented op counter
/// as id, the deadline (tick + 1000 x timeout when `timeout` is positive as a 64-bit value, else
/// 0), the callback and its context. Leaves the new id in `v0`.
pub fn buddy_api_set_pending_op(
    c: &mut Cpu,
    self_: u32,
    op: u32,
    callback: u32,
    context: u32,
    timeout: u64,
) -> R<()> {
    let deadline: u32 = if (timeout as i64) <= 0 {
        0
    } else {
        let aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
        let tick = gcall(c, PROTO_ARIES_TICK, [aries])?;
        tick.wrapping_add((timeout as u32).wrapping_mul(BUDDY_MS_PER_SECOND))
    };
    let slot_base = self_.wrapping_add(op.wrapping_mul(BUDDY_OP_SIZE));
    let tag = rd32(c, BUDDY_OP_CODES.wrapping_add(op.wrapping_shl(2)));
    let slot = slot_base.wrapping_add(BUDDY_OPS);
    wr32(c, slot, tag);
    let id = sx(rd32(c, self_.wrapping_add(BUDDY_OP_COUNTER)).wrapping_add(1));
    wr32(c, self_.wrapping_add(BUDDY_OP_COUNTER), id as u32);
    wr32(c, slot.wrapping_add(BUDDY_OP_ID), id as u32);
    wr32(c, slot.wrapping_add(BUDDY_OP_ARG), context);
    wr32(c, slot.wrapping_add(BUDDY_OP_FN), callback);
    wr32(c, slot.wrapping_add(BUDDY_OP_DEADLINE), deadline);
    c.g[V0][0] = id;
    Ok(())
}

// --- BuddyApi_Create. --------------------------------------------------------------------------

/// `BuddyApi* BuddyApi_Create(const char* product, const char* version)` (0x3f0710): allocate
/// and clear the `0x50c`-byte object, copy the two strings, create the Aries connection
/// (`0x8000`-byte buffer), store it and start the op counter at 100; 0 when allocation fails.
pub fn buddy_api_create(c: &mut Cpu, product: u32, version: u32) -> R<u32> {
    let obj = gcall(c, LOBBY_MEM_ALLOC, [BUDDY_SIZE])?;
    if obj == 0 {
        return Ok(0);
    }
    gcall(c, MEMSET, [obj, 0, BUDDY_SIZE])?;
    gcall(
        c,
        TAG_FIELD_STRNZCPY,
        [
            obj.wrapping_add(BUDDY_PRODUCT_NAME),
            BUDDY_STRING_SIZE,
            product,
        ],
    )?;
    gcall(
        c,
        TAG_FIELD_STRNZCPY,
        [obj.wrapping_add(BUDDY_VERSION), BUDDY_STRING_SIZE, version],
    )?;
    let aries = gcall(c, PROTO_ARIES_CREATE, [BUDDY_ARIES_BUFFER])?;
    wr32(c, obj.wrapping_add(BUDDY_ARIES), aries);
    wr32(c, obj.wrapping_add(BUDDY_OP_COUNTER), BUDDY_FIRST_OP);
    Ok(obj)
}

// --- BuddyApi_Destroy. -------------------------------------------------------------------------

/// `void BuddyApi_Destroy(BuddyApi* self)` (0x3f07a0): release a pending lookup through its
/// release callback, clear the lookup field, disconnect, flush the roster, destroy the Aries
/// connection and free the object.
pub fn buddy_api_destroy(c: &mut Cpu, self_: u32) -> R<()> {
    let lookup = rd32(c, self_.wrapping_add(BUDDY_LOOKUP));
    if lookup != 0 {
        let release = rd32(c, lookup.wrapping_add(BUDDY_LOOKUP_RELEASE));
        gcall(c, release, [lookup])?;
        wr32(c, self_, 0);
    }
    gcall(c, BUDDY_API_DISCONNECT, [self_])?;
    gcall(c, BUDDY_API_FLUSH_ROSTER, [self_])?;
    let aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
    gcall(c, PROTO_ARIES_DESTROY, [aries])?;
    gcall(c, LOBBY_MEM_FREE, [self_])?;
    Ok(())
}

// --- BuddyApi_Config. --------------------------------------------------------------------------

/// `int BuddyApi_Config(BuddyApi* self, const char* pres, u32 product, const char* codes,
/// int arg)` (0x3f0818): copy `pres`, store the product and `arg`, keep up to four two-letter
/// lowercase codes from `codes` (as halfwords, first letter in the high byte), store their
/// count and return 0.
pub fn buddy_api_config(
    c: &mut Cpu,
    self_: u32,
    pres: u32,
    product: u32,
    codes: u32,
    accept_dotted: u32,
) -> R<u32> {
    gcall(
        c,
        TAG_FIELD_STRNZCPY,
        [self_.wrapping_add(BUDDY_PRES), BUDDY_STRING_SIZE, pres],
    )?;
    wr32(c, self_.wrapping_add(BUDDY_PRODUCT), product);
    let mut src = codes;
    let mut dst = self_.wrapping_add(BUDDY_CODES);
    let mut count: u32 = 0;
    loop {
        if (c.lb(src) as i64) < 97 {
            break;
        }
        if (c.lb(src.wrapping_add(1)) as i64) < 97 {
            break;
        }
        c.sh(dst, 0);
        count = count.wrapping_add(1);
        let more = (sx(count) as i64) < 4;
        let b0 = c.lbu(src) as u32;
        let v1 = sx(((b0 << 24) as i32 >> 16) as u32);
        c.sh(dst, v1);
        let b1 = c.lbu(src.wrapping_add(1)) as u32;
        src = src.wrapping_add(2);
        let v0 = sx(((b1 << 24) as i32 >> 24) as u32);
        c.sh(dst, v1 | v0);
        dst = dst.wrapping_add(2);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BUDDY_CONFIG_CODE_HEAD);
        }
    }
    wr32(c, self_.wrapping_add(BUDDY_ACCEPT_DOTTED), accept_dotted);
    wr32(c, self_.wrapping_add(BUDDY_CODE_COUNT), count);
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_api_lookup_product(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_lookup_product(
        c,
        arg64(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

fn a_buddy_api_debug_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_debug_packet(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_buddy_api_send_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_send_packet(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_buddy_api_strip_user_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_strip_user_name(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_buddy_api_set_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_set_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_buddy_api_set_pending_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_set_pending_op(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg64(c, 4));
    done_void(c, ra, r);
}

fn a_buddy_api_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_create(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_buddy_api_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_destroy(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_buddy_api_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_config(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_fe20,
        a_buddy_api_lookup_product,
        "BuddyApi_LookupProduct",
    ),
    (
        0x003e_ff40,
        a_buddy_api_debug_packet,
        "BuddyApi_DebugPacket",
    ),
    (0x003f_00d8, a_buddy_api_send_packet, "BuddyApi_SendPacket"),
    (
        0x003f_0150,
        a_buddy_api_strip_user_name,
        "BuddyApi_StripUserName",
    ),
    (0x003f_0610, a_buddy_api_set_state, "BuddyApi_SetState"),
    (
        0x003f_0658,
        a_buddy_api_set_pending_op,
        "BuddyApi_SetPendingOp",
    ),
    (0x003f_0710, a_buddy_api_create, "BuddyApi_Create"),
    (0x003f_07a0, a_buddy_api_destroy, "BuddyApi_Destroy"),
    (0x003f_0818, a_buddy_api_config, "BuddyApi_Config"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2700;
    const MAGIC: u32 = 0x5e21_0001;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;

    const CFG_ALLOC: u32 = 0x0;
    const CFG_ARIES: u32 = 0x4;
    const CFG_TICK: u32 = 0x8;

    const J_PRINTF: u32 = JOURNAL;
    const J_SEND_PACKET: u32 = JOURNAL + 0x80;
    const J_SETSTATE: u32 = JOURNAL + 0xa0;
    const J_SEND_T0: u32 = JOURNAL + 0xc0;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_tag_strnzcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_strnzcpy),
                ssx3_ee::s14::f_003ebb60__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_debug_printf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_debug_printf),
                ssx3_ee::s14::f_003efed0__generated,
            );
        }
        if c.g[A1][0] as u32 == BUDDY_FMT_PACKET_HEADER {
            for i in 0..4usize {
                c.bus.write64(J_PRINTF + 8 * i as u32, c.g[T0 + i][0]);
            }
            let sp = c.g[SP][0] as u32;
            for (i, off) in [0u32, 8, 0x10].into_iter().enumerate() {
                let w = c.bus.read32(sp.wrapping_add(off));
                c.bus.write32(J_PRINTF + 0x40 + 4 * i as u32, w);
            }
        }
        answer(c, 0);
    }

    fn fake_debug_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_debug_packet),
                ssx3_ee::s14::f_003eff40__generated,
            );
        }
        let a1 = c.g[A1][0] as u32;
        if a1 == c.g[SP][0] as u32 {
            for i in 0..4u32 {
                let w = c.bus.read32(a1.wrapping_add(4 * i));
                c.bus.write32(J_SETSTATE + 4 * i, w);
            }
        } else if a1 == BUDDY_FMT_SEND {
            let a2 = c.g[A2][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(a2.wrapping_add(4 * i));
                c.bus.write32(J_SEND_PACKET + 4 * i, w);
            }
        }
        answer(c, 0);
    }

    fn fake_proto_aries_send(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_proto_aries_send),
                ssx3_ee::s14::f_003f5910__generated,
            );
        }
        c.bus.write64(J_SEND_T0, c.g[T0][0]);
        answer(c, 0);
    }

    fn fake_proto_aries_tick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_proto_aries_tick),
                ssx3_ee::s14::f_003f5d88__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_TICK);
        answer(c, v);
    }

    fn fake_proto_aries_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_proto_aries_create),
                ssx3_ee::s14::f_003f5478__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_ARIES);
        answer(c, v);
    }

    fn fake_proto_aries_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_proto_aries_destroy),
                ssx3_ee::s14::f_003f55b8__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_disconnect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_disconnect),
                ssx3_ee::s14::f_003f0b50__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_flush_roster(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_roster),
                ssx3_ee::s14::f_003f0be0__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_lobby_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_alloc),
                ssx3_ee::s06::f_002591e8__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_ALLOC);
        answer(c, v);
    }

    fn fake_lobby_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_free),
                ssx3_ee::s06::f_00259210__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let val = (c.g[A1][0] as u32) as u8;
        let n = (c.g[A2][0] as u32).min(0x2000);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, dst);
    }

    fn fake_strchr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strchr),
                ssx3_ee::s15::f_00416404__generated,
            );
        }
        let s = c.g[A0][0] as u32;
        let ch = c.g[A1][0] as u8;
        let mut out = 0u32;
        let mut i = 0u32;
        loop {
            if i > 0x200 {
                break;
            }
            let b = c.bus.read8(s.wrapping_add(i));
            if b == ch {
                out = s.wrapping_add(i);
                break;
            }
            if b == 0 {
                break;
            }
            i += 1;
        }
        answer(c, out);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EBB60),
            fake_tag_strnzcpy,
            prev_cell(fake_tag_strnzcpy),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EFED0),
            fake_debug_printf,
            prev_cell(fake_debug_printf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EFF40),
            fake_debug_packet,
            prev_cell(fake_debug_packet),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5910),
            fake_proto_aries_send,
            prev_cell(fake_proto_aries_send),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5D88),
            fake_proto_aries_tick,
            prev_cell(fake_proto_aries_tick),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5478),
            fake_proto_aries_create,
            prev_cell(fake_proto_aries_create),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F55B8),
            fake_proto_aries_destroy,
            prev_cell(fake_proto_aries_destroy),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0B50),
            fake_disconnect,
            prev_cell(fake_disconnect),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0BE0),
            fake_flush_roster,
            prev_cell(fake_flush_roster),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_002591E8),
            fake_lobby_alloc,
            prev_cell(fake_lobby_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210),
            fake_lobby_free,
            prev_cell(fake_lobby_free),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416404),
            fake_strchr,
            prev_cell(fake_strchr),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            for i in 0..0x80u32 {
                c.bus.write32(CFG + 4 * i, 0);
            }
            for i in 0..0x100u32 {
                c.bus.write32(JOURNAL + 4 * i, 0);
            }
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- BuddyApi_LookupProduct. ---------------------------------------------------------------
    // Branches reached: empty table (id 0 first); non-matching product entries; matching product
    // with count 0, -1 and negative high word (skip); matching code in the first/second/third
    // entry and at the first/second/third code slot; inner code scan exhausting its count and
    // advancing to the next entry; noncanonical high words in product/name/size. Event back
    // edges are not made due by the fixtures.

    result_pair!(
        old_lookup_product,
        new_lookup_product,
        ssx3_ee::s14::f_003efe20__generated,
        a_buddy_api_lookup_product
    );

    #[test]
    fn buddy_api_lookup_product_boundary() {
        const TEST_PRODUCT: u32 = 0x5353_5833;
        const OTHER_PRODUCT: u32 = 0x4e42_4133;
        const CODES: [u16; 3] = [0x656e, 0x6672, 0xfffe];
        const NAME_BUF: u32 = DATA + 0x11000;
        const CODE_BUF: u32 = DATA + 0x11200;
        run(
            old_lookup_product,
            new_lookup_product,
            0x003e_fe20,
            160,
            &|c, r, seed| {
                for i in 0..32u32 {
                    put32(c, BUDDY_PRODUCT_TABLE + 4 * i, 0);
                }
                fill(c, r, NAME_BUF, 0x10);
                let mut wanted = [CODES[0], CODES[1], CODES[2]];
                let variant = seed % 16;
                let product: u64 = if variant == 13 {
                    0x0000_0001_0000_0000u64 | TEST_PRODUCT as u64
                } else {
                    TEST_PRODUCT as u64
                };
                let mut count: u64 = match variant {
                    2 => 0,
                    3 | 12 => u64::MAX,
                    4 | 5 => 1,
                    6 | 7 | 8 | 9 | 13 | 14 => 2,
                    10 => 3,
                    _ => 1,
                };
                if variant == 12 {
                    count = 0xffff_ffff_0000_0001;
                }
                let size: u64 = if variant == 14 {
                    0x0000_0001_0000_0014u64
                } else {
                    [0x14u64, 1, 8, 2][(seed / 9 % 4) as usize]
                };
                let name: u64 = if variant == 14 {
                    0x0000_0002_0000_0000u64 | NAME_BUF as u64
                } else {
                    NAME_BUF as u64
                };
                // (entries: (is_ours, code)) pairs for this variant.
                let rows: &[(bool, u16)] = match variant {
                    0 | 11 | 15 => &[],
                    1 => &[(false, CODES[0])],
                    2 | 3 | 12 | 13 => &[(true, CODES[0])],
                    4 | 14 => &[(true, CODES[0])],
                    5 => &[(true, CODES[1])],
                    6 => &[(true, CODES[0])],
                    7 => &[(true, CODES[2])],
                    8 => &[(false, CODES[0]), (true, CODES[0])],
                    9 => &[(true, CODES[2]), (true, CODES[0])],
                    10 => &[(true, CODES[2]), (true, CODES[2]), (true, CODES[0])],
                    _ => &[],
                };
                for (i, &(ours, code)) in rows.iter().enumerate() {
                    let e = BUDDY_PRODUCT_TABLE + PRODUCT_ENTRY_SIZE * i as u32;
                    let id = if ours { TEST_PRODUCT } else { OTHER_PRODUCT };
                    put32(c, e, id);
                    c.bus.write16(e + PRODUCT_ENTRY_CODE, code);
                    c.bus
                        .write16(e + PRODUCT_ENTRY_CODE + 2, r.next_u32() as u16);
                    let name_at = DATA + 0x11400 + 0x40 * i as u32;
                    put_cstr(c, name_at, b"name");
                    put32(c, e + PRODUCT_ENTRY_NAME, name_at);
                }
                if variant == 6 {
                    wanted = [CODES[1], CODES[0], CODES[2]];
                } else if variant == 9 {
                    wanted = [CODES[1], CODES[0], CODES[0]];
                } else if variant == 10 {
                    wanted = [CODES[1], CODES[1], CODES[0]];
                }
                for j in 0..3u32 {
                    c.bus.write16(CODE_BUF + 2 * j, wanted[j as usize]);
                }
                c.g[A0][0] = sx(DATA + 0x11800);
                c.g[A1][0] = product;
                c.g[A2][0] = sx(CODE_BUF);
                c.g[A3][0] = count;
                c.g[T0][0] = name;
                c.g[T1][0] = size;
            },
        );
    }

    // --- BuddyApi_DebugPacket. -----------------------------------------------------------------
    // Branches reached: event kind (-1) with code -1 (conn), disconnected (disc) and other;
    // ordinary kind with zero code (default ----) and other code; empty/DEL-first data; printable
    // text with tab/LF/CR; control after text (binary); control first and high-bit first (null);
    // high-bit mid-text (binary); 512/513-character text (line/long); DEL mid-text (stops scan);
    // vertical tab (binary). Event back edges are not made due.

    result_pair!(
        old_debug_packet,
        new_debug_packet,
        ssx3_ee::s14::f_003eff40__generated,
        a_buddy_api_debug_packet
    );

    #[test]
    fn buddy_api_debug_packet_boundary() {
        const PREFIX: u32 = DATA + 0x11000;
        const PACKET: u32 = DATA + 0x11100;
        const TEXT: u32 = DATA + 0x11200;
        const SELF: u32 = DATA + 0x11800;
        run(
            old_debug_packet,
            new_debug_packet,
            0x003e_ff40,
            240,
            &|c, r, seed| {
                fill(c, r, TEXT, 0x120);
                let variant = seed % 13;
                let data: Vec<u8> = match variant {
                    0 => b"".to_vec(),
                    1 => b"\x7fabc".to_vec(),
                    2 => b"hello world".to_vec(),
                    3 => b"a\tb\nc".to_vec(),
                    4 => b"a\rb".to_vec(),
                    5 => b"ab\x01cd".to_vec(),
                    6 => b"\x01ab".to_vec(),
                    7 => b"\x80zz".to_vec(),
                    8 => vec![b'x'; 512],
                    9 => vec![b'y'; 513],
                    10 => b"abc\x7fdef".to_vec(),
                    11 => b"a\x0bb".to_vec(),
                    _ => b"x\x80y".to_vec(),
                };
                for (i, b) in data.iter().enumerate() {
                    c.bus.write8(TEXT + i as u32, *b);
                }
                c.bus.write8(TEXT + data.len() as u32, 0);
                put_cstr(c, PREFIX, b"recv: ");
                let kind = [u32::MAX, 0x5053_4554, 0x8a8b_8c8d][(seed / 13 % 3) as usize];
                let code = [0u32, u32::MAX, BUDDY_CODE_DISCONNECTED, 0x6162_6364]
                    [(seed / 39 % 4) as usize];
                put32(c, PACKET + BUDDY_PACKET_TYPE, r.next_u32());
                put32(c, PACKET + BUDDY_PACKET_KIND, kind);
                put32(c, PACKET + BUDDY_PACKET_CODE, code);
                put32(c, PACKET + BUDDY_PACKET_DATA, TEXT);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(PREFIX);
                c.g[A2][0] = sx(PACKET);
            },
        );
    }

    // --- BuddyApi_SendPacket. ------------------------------------------------------------------
    // Branches reached: debug hook absent and present; kind PSET/other/-1; empty, text and long
    // data (the data pointer is forwarded); ProtoAriesSend's T0 = -1 lane and DebugPacket's
    // stack record are journaled.

    result_pair!(
        old_send_packet,
        new_send_packet,
        ssx3_ee::s14::f_003f00d8__generated,
        a_buddy_api_send_packet
    );

    #[test]
    fn buddy_api_send_packet_boundary() {
        const SELF: u32 = DATA + 0x13000;
        const ARIES: u32 = DATA + 0x13600;
        const SEND_DATA: u32 = DATA + 0x13800;
        run(
            old_send_packet,
            new_send_packet,
            0x003f_00d8,
            120,
            &|c, r, seed| {
                fill(c, r, SELF, 0x520 / 4);
                put32(c, SELF + BUDDY_ARIES, ARIES);
                let debug_fn = if seed % 2 == 0 {
                    0
                } else {
                    BUDDY_API_DEBUG_PACKET
                };
                put32(c, SELF + BUDDY_DEBUG_FN, debug_fn);
                fill(c, r, SEND_DATA, 0x180);
                let text: Vec<u8> = match seed / 2 % 3 {
                    0 => Vec::new(),
                    1 => b"SHOW=CHAT\nSTAT=1\n".to_vec(),
                    _ => vec![b'z'; 600],
                };
                put_cstr(c, SEND_DATA, &text);
                let kind = [0x5053_4554u32, 0x4449_5343, u32::MAX][(seed / 6 % 3) as usize];
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(kind);
                c.g[A2][0] = sx(SEND_DATA);
            },
        );
    }

    // --- BuddyApi_StripUserName. ---------------------------------------------------------------
    // Branches reached: no separator; '@' only; '/' only; '@' before '/'; '/' before '@'; empty;
    // only '@'; only '/'; both separators with nothing after. The second strchr result is
    // compared in RESULT.

    result_pair!(
        old_strip_user_name,
        new_strip_user_name,
        ssx3_ee::s14::f_003f0150__generated,
        a_buddy_api_strip_user_name
    );

    #[test]
    fn buddy_api_strip_user_name_boundary() {
        const NAME: u32 = DATA + 0x14000;
        run(
            old_strip_user_name,
            new_strip_user_name,
            0x003f_0150,
            72,
            &|c, r, seed| {
                fill(c, r, NAME, 0x40);
                let text: &[u8] = match seed % 9 {
                    0 => b"rider",
                    1 => b"rider@ea.com",
                    2 => b"rider/ps2",
                    3 => b"rider@ea.com/ps2",
                    4 => b"rider/ps2@ea",
                    5 => b"",
                    6 => b"@",
                    7 => b"/",
                    _ => b"@x/",
                };
                put_cstr(c, NAME, text);
                c.g[A0][0] = sx(NAME);
            },
        );
    }

    // --- BuddyApi_SetState. --------------------------------------------------------------------
    // Branches reached: no callback (v0 left as 0x636f0000) and callback present (the event record
    // {"conn", state, 0, 0} is journaled through the callback, state 0/1/5/6/-1, context 0 and
    // nonzero).

    result_pair!(
        old_set_state,
        new_set_state,
        ssx3_ee::s14::f_003f0610__generated,
        a_buddy_api_set_state
    );

    #[test]
    fn buddy_api_set_state_boundary() {
        const SELF: u32 = DATA + 0x15000;
        run(
            old_set_state,
            new_set_state,
            0x003f_0610,
            120,
            &|c, r, seed| {
                fill(c, r, SELF, 0x520 / 4);
                let callback = if seed % 3 == 0 {
                    0
                } else {
                    BUDDY_API_DEBUG_PACKET
                };
                let state_arg = [0u32, 1, 0xdead_beef, 0xffff_ffff][(seed / 7 % 4) as usize];
                put32(c, SELF + BUDDY_STATE_FN, callback);
                put32(c, SELF + BUDDY_STATE_ARG, state_arg);
                let state = [0u32, 1, 5, 6, 0xffff_ffff][(seed / 3 % 5) as usize];
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(state);
            },
        );
    }

    // --- BuddyApi_SetPendingOp. ----------------------------------------------------------------
    // Branches reached: timeout 0/-1 (no tick call, zero deadline); positive timeout 1/7 (tick
    // plus 1000 x timeout); positive high-word-only and negative high-word patterns of the full
    // 64-bit timeout; ops 0..2; counter wrap; tick addition wrap; all five store positions.

    result_pair!(
        old_set_pending_op,
        new_set_pending_op,
        ssx3_ee::s14::f_003f0658__generated,
        a_buddy_api_set_pending_op
    );

    #[test]
    fn buddy_api_set_pending_op_boundary() {
        const SELF: u32 = DATA + 0x16000;
        const ARIES: u32 = DATA + 0x16800;
        run(
            old_set_pending_op,
            new_set_pending_op,
            0x003f_0658,
            120,
            &|c, r, seed| {
                fill(c, r, SELF, 0x520 / 4);
                put32(c, BUDDY_OP_CODES, 0x6164_6475);
                put32(c, BUDDY_OP_CODES + 4, 0x6465_6c75);
                put32(c, BUDDY_OP_CODES + 8, 0x7365_6e64);
                put32(c, SELF + BUDDY_ARIES, ARIES);
                let counter = if seed % 11 == 0 {
                    0xffff_ffff
                } else {
                    r.next_u32()
                };
                put32(c, SELF + BUDDY_OP_COUNTER, counter);
                let tick = if seed % 7 == 0 {
                    0xffff_fff0
                } else {
                    r.next_u32()
                };
                put32(c, CFG + CFG_TICK, tick);
                let timeout: u64 = match (seed / 3) % 6 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 1,
                    3 => 7,
                    4 => 0x0000_0002_0000_0000,
                    _ => 0xffff_ffff_0000_0001,
                };
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(seed % 3);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = timeout;
            },
        );
    }

    // --- BuddyApi_Create. ----------------------------------------------------------------------
    // Branches reached: allocation fails (returns 0, no further calls); allocation succeeds and
    // ProtoAriesCreate answers 0; allocation succeeds and it answers a connection; object cleared
    // by memset and the two stores.

    result_pair!(
        old_create,
        new_create,
        ssx3_ee::s14::f_003f0710__generated,
        a_buddy_api_create
    );

    #[test]
    fn buddy_api_create_boundary() {
        const OBJECT: u32 = DATA + 0x17000;
        const ARIES: u32 = DATA + 0x17800;
        const PRODUCT: u32 = DATA + 0x17a00;
        const VERSION: u32 = DATA + 0x17b00;
        run(old_create, new_create, 0x003f_0710, 60, &|c, r, seed| {
            fill(c, r, OBJECT, 0x520 / 4);
            let outcome = seed % 3;
            put32(c, CFG + CFG_ALLOC, if outcome == 0 { 0 } else { OBJECT });
            put32(c, CFG + CFG_ARIES, if outcome == 2 { ARIES } else { 0 });
            fill(c, r, PRODUCT, 0x40 / 4);
            put_cstr(c, PRODUCT, b"SSX3");
            fill(c, r, VERSION, 0x40 / 4);
            put_cstr(c, VERSION, b"1.0");
            c.g[A0][0] = sx(PRODUCT);
            c.g[A1][0] = sx(VERSION);
        });
    }

    // --- BuddyApi_Destroy. ---------------------------------------------------------------------
    // Branches reached: no pending lookup; pending lookup released through its release callback
    // (field cleared) with both zero and nonzero Aries connection; all five/ four subsequent
    // calls.

    result_pair!(
        old_destroy,
        new_destroy,
        ssx3_ee::s14::f_003f07a0__generated,
        a_buddy_api_destroy
    );

    #[test]
    fn buddy_api_destroy_boundary() {
        const SELF: u32 = DATA + 0x18000;
        const LOOKUP: u32 = DATA + 0x18800;
        const ARIES: u32 = DATA + 0x18900;
        run(old_destroy, new_destroy, 0x003f_07a0, 60, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            fill(c, r, LOOKUP, 0x40 / 4);
            let has_lookup = seed % 2 == 1;
            put32(c, SELF + BUDDY_LOOKUP, if has_lookup { LOOKUP } else { 0 });
            put32(
                c,
                SELF + BUDDY_ARIES,
                if seed / 2 % 2 == 1 { ARIES } else { 0 },
            );
            put32(c, LOOKUP + BUDDY_LOOKUP_RELEASE, LOBBY_MEM_FREE);
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- BuddyApi_Config. ----------------------------------------------------------------------
    // Branches reached: empty codes; uppercase first/second letter; one-letter code (second byte
    // NUL); more than four codes (loop's own exit); one/two/three/four codes; bytes >= 0x80 as
    // first and second letter; empty and long presence strings.

    result_pair!(
        old_config,
        new_config,
        ssx3_ee::s14::f_003f0818__generated,
        a_buddy_api_config
    );

    #[test]
    fn buddy_api_config_boundary() {
        const SELF: u32 = DATA + 0x19000;
        const PRES: u32 = DATA + 0x19800;
        const CODES: u32 = DATA + 0x19900;
        run(old_config, new_config, 0x003f_0818, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            let pres: &[u8] = if seed / 9 % 2 == 0 {
                b""
            } else {
                b"a presence string that is longer than the sixty-four bytes kept"
            };
            fill(c, r, PRES, 0x80 / 4);
            put_cstr(c, PRES, pres);
            let codes: &[u8] = match seed % 9 {
                0 => b"enfrdejp",
                1 => b"enja",
                2 => b"e",
                3 => b"",
                4 => b"EN",
                5 => b"en{|",
                6 => b"en\x80a",
                7 => b"e\x80",
                _ => b"abcdefghij",
            };
            fill(c, r, CODES, 0x20 / 4);
            put_cstr(c, CODES, codes);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(PRES);
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(CODES);
            c.g[T0][0] = sx(r.next_u32());
        });
    }
}

//! `lobbyutil_5` (dirtysock, lobby utilities), native (`docs/plans/single-loop.md`, cluster n21,
//! list `list-n21-dirtysock-lobbyutil-5`): the MD5 helpers, the lobby stream cipher, and the
//! hostname lookup / DirtyRPC network requests.
//!
//! The MD5 context, the lobby cipher state, the lookup object and DirtyRpc's request
//! descriptors stay in guest RAM at their addresses and layouts, accessed through the named
//! offsets below. Calls to every other function (including same-unit functions not in this
//! file) stay `gcall`/`call_full` by address so the call logs match the old bodies'.
//! `SocketLookup_Done`, `SocketLookup_Free` and `SocketLookup_Create` lay out the two word
//! stack arguments of `DirtyRpc_Call` in a scratch frame of the old size (`0x60`/`0x50`/`0x60`);
//! those words are filled by typed code and lent to one call.
//!
//! Native since n47 (formerly held under Rule 4):
//!
//! - `Lobby_EncryptString` (0x003f35d0) / `Lobby_DecryptString` (0x003f3748): the cipher context
//!   (`0x108` bytes), the stream byte and the character byte are a lent scratch frame handed to
//!   this unit's typed `lobby_cipher_init` / `lobby_cipher_apply` (direct Rust calls, no longer
//!   legacy callees). The shared cipher state stays in guest RAM (`0x0051eef8`). The first
//!   character byte of `Lobby_EncryptString` with a null input was uninitialised stack in the
//!   old body: it starts at 0 here.
//! - `NetConnStartup` (0x003f3b18) / `NetConnQuery` (0x003f3bc8): the request record is filled by
//!   the owned core [`dirty_rpc_init_request`] (`DirtyRpc_InitRequest`, which stays an unlisted
//!   generated body for other callers) and lent to `DirtyRpc_Call`. `DirtyRpc_Call` itself is
//!   the SIF/IOP exchange: a real boundary, so its two outgoing stack words and the reply word
//!   `NetConnQuery` reads back are an ABI view (a lent scratch frame), by plain address.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the outgoing `DirtyRpc_Call` stack words), event delivery in the loops (the
//! 60 Hz boundary fixtures never make an event due), stale argument registers for callees
//! that ignore them, and the dead leftovers of void functions apart from the two values the
//! old epilogues leave live (`CryptMD5_Init`'s digest D word and `CryptMD5_Final`'s 16).
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CRYPT_MD5_TRANSFORM: u32 = 0x003f_2220;
const DIRTY_RPC_IS_STARTED: u32 = 0x003f_5470;
const DIRTY_RPC_STARTUP: u32 = 0x003f_5000;
const DIRTY_RPC_INIT_IOP: u32 = 0x003f_4d68;
const LOBBY_CIPHER_INIT: u32 = 0x003f_33b0;
const SOCKET_LOOKUP_CREATE: u32 = 0x003f_39c8;
const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const NET_RPC_ALLOC: u32 = 0x0025_6bb0;
const NET_RPC_FREE: u32 = 0x0025_6bd8;
const MEMSET: u32 = 0x0041_6210;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `CryptMD5Context`: byte count, four digest words, then the 64-byte block.
const MD5_COUNT: u32 = 0x0;
const MD5_STATE_A: u32 = 0x4;
const MD5_STATE_B: u32 = 0x8;
const MD5_STATE_C: u32 = 0xc;
const MD5_STATE_D: u32 = 0x10;
const MD5_BLOCK: u32 = 0x14;
const MD5_BLOCK_BYTES: u32 = 64;
const MD5_LENGTH_FIELD: u32 = MD5_BLOCK + MD5_BLOCK_BYTES - 8;
const MD5_DIGEST_BYTES: u32 = 16;
const MD5_HEX_TABLE_GP: u32 = 0x1aa8;
const MD5_INITIAL_STATE: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

/// The DirtyRpc state block, its service directory (begin/end pointers of 16-byte entries) and
/// the layout of a request handle record (`NetLib_resolveService`).
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const RPC_DIRECTORY_BEGIN: u32 = 0x4d88;
const RPC_DIRECTORY_END: u32 = 0x4d8c;
const RPC_DIRECTORY_CACHED_ENTRIES: i32 = 129;
const RPC_ENTRY_SIZE: u32 = 0x10;
const RPC_HANDLE_INDEX: u32 = 0x0;
const RPC_HANDLE_MODULE: u32 = 0x4;
const RPC_HANDLE_FUNC: u32 = 0x8;
const RPC_HANDLE_ID: u32 = 0xc;

/// `NetConn*` gp-relative state (open flag, IOP module id) and request tags.
const NET_CONN_OPEN_GP: u32 = 0x1ab0;
const NET_CONN_MODULE_GP: u32 = 0x1ab4;
const NET_RPC_SERVICE: u32 = 0x6e65_7477; // "netw"
const NET_RPC_CREATE: u32 = 0x6372_6561; // "crea"
const NET_RPC_LIST: u32 = 0x6c69_7374; // "list"
const NET_RPC_STARTUP_TAG: u32 = 0x3137_3331; // "1731"

/// The key text the shared lobby cipher is stirred with, and its scratch layout in the
/// `Lobby_EncryptString` / `Lobby_DecryptString` frames.
const LOBBY_CIPHER_PARANOID_KEY: u32 = 0x0049_7018;
const LOBBY_CIPHER_FRAME: u32 = 0x1b0;
const LOBBY_CIPHER_CHAR: u32 = 0x110;
const LOBBY_CIPHER_STREAM: u32 = 0x111;

/// Loop back-edge heads of the MD5 loops.
const MD5_UPDATE_STRING: u32 = 0x003f_3168;
const MD5_UPDATE_COPY: u32 = 0x003f_31a0;
const MD5_FINAL_PAD: u32 = 0x003f_3250;
const MD5_FINAL_DIGEST: u32 = 0x003f_32d0;
const MD5_FINAL_CLEAR: u32 = 0x003f_3368;

/// `LobbyCipherState`: 256-byte permutation, cursor byte and accumulator word.
const LOBBY_CIPHER_BYTES: u32 = 256;
const LOBBY_CIPHER_MASK: u32 = LOBBY_CIPHER_BYTES - 1;
const LOBBY_CIPHER_CURSOR: u32 = LOBBY_CIPHER_BYTES;
const LOBBY_CIPHER_ACCUMULATOR: u32 = 0x104;
const LOBBY_CIPHER_CRC_TABLE: u32 = 0x0049_6c08;
const LOBBY_CIPHER_STATIC_STATE: u32 = 0x0051_eef8;
const LOBBY_CIPHER_STATIC_KEY: u32 = 0x0049_7008;
const LOBBY_CIPHER_STATIC_ROUNDS: u32 = 10;
const LOBBY_CIPHER_INITIALIZED_GP: u32 = 0x1aac;
const LOBBY_CIPHER_INIT_FILL: u32 = 0x003f_3418;
const LOBBY_CIPHER_INIT_KEY_LENGTH: u32 = 0x003f_3458;
const LOBBY_CIPHER_INIT_SHUFFLE: u32 = 0x003f_3498;
const LOBBY_CIPHER_APPLY_BYTE: u32 = 0x003f_3550;

/// `SocketLookup`: status word, resolved address, the two callbacks, remote handle.
const LOOKUP_STATUS: u32 = 0x0;
const LOOKUP_ADDRESS: u32 = 0x4;
const LOOKUP_DONE_CALLBACK: u32 = 0x8;
const LOOKUP_FREE_CALLBACK: u32 = 0xc;
const LOOKUP_REMOTE_HANDLE: u32 = 0x58;
const LOOKUP_SIZE: u32 = 0x5c;

/// DirtyRpc service/request selectors (`name`/`done`/`addr`/`free`/`look`).
const RPC_SERVICE_NAME: u32 = 0x6e61_6d65;
const RPC_LOOKUP_DONE: u32 = 0x646f_6e65;
const RPC_LOOKUP_ADDRESS: u32 = 0x6164_6472;
const RPC_LOOKUP_FREE: u32 = 0x6672_6565;
const RPC_LOOKUP_CREATE: u32 = 0x6c6f_6f6b;

const LOOKUP_RPC_DONE_DESC: u32 = 0x0051_f000;
const LOOKUP_RPC_FREE_DESC: u32 = 0x0051_f010;
const LOOKUP_RPC_CREATE_DESC: u32 = 0x0051_f020;
const LOOKUP_DONE_ADDR: u32 = 0x003f_3860;
const LOOKUP_FREE_ADDR: u32 = 0x003f_3940;
const LOOKUP_SYNC_HEAD: u32 = 0x003f_3ae0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally. The old frames of the DirtyRpc callers only hold the two outgoing stack words
/// (and saves), so the same frame size keeps those words where `DirtyRpc_Call` reads them.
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
/// whole 64 bits of `v0`.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The remainder `c.hi[0]` of the EE signed `div rs, rt` on the low words of `n` and `d`.
fn div_rem(n: u32, d: u32) -> u32 {
    let n = n as i32;
    let d = d as i32;
    if d == 0 {
        n as u32
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        (n % d) as u32
    }
}

// --- CryptMD5_Init. ---------------------------------------------------------------------------

/// `void CryptMD5_Init(CryptMD5Context* ctx)` (0x3f30f0): seed the four digest words and clear
/// the byte count. The old epilogue leaves the initial D word in `v0`.
pub fn crypt_md5_init(c: &mut Cpu, ctx: u32) -> u32 {
    c.sw(ctx.wrapping_add(MD5_STATE_A), MD5_INITIAL_STATE[0] as u64);
    c.sw(ctx.wrapping_add(MD5_STATE_D), MD5_INITIAL_STATE[3] as u64);
    c.sw(ctx.wrapping_add(MD5_STATE_B), MD5_INITIAL_STATE[1] as u64);
    c.sw(ctx.wrapping_add(MD5_STATE_C), MD5_INITIAL_STATE[2] as u64);
    c.sw(ctx.wrapping_add(MD5_COUNT), 0);
    MD5_INITIAL_STATE[3]
}

// --- CryptMD5_Update. -------------------------------------------------------------------------

/// `void CryptMD5_Update(ctx, const void* data, u64 len)` (0x3f3128): a negative `len` (whole
/// 64-bit signed) scans `data` for the NUL terminator first; then feed `len` bytes into the
/// block, calling `CryptMD5_Transform` each time the 64-byte block fills. The context address
/// is forwarded whole to the transform.
pub fn crypt_md5_update(c: &mut Cpu, ctx: u64, data: u32, len: u64) -> R<()> {
    let ctx_addr = ctx as u32;
    let mut data_ptr = data;
    let mut count_left = len;
    if (count_left as i64) < 0 {
        let first = c.lbu(data_ptr);
        count_left = 0;
        if first != 0 {
            count_left = 1;
            loop {
                let at = data_ptr.wrapping_add(count_left as u32);
                let ch = c.lbu(at);
                if ch != 0 {
                    count_left = sx((count_left as u32).wrapping_add(1));
                    if event_due(c) {
                        deliver_event_here(c, MD5_UPDATE_STRING);
                    }
                } else {
                    break;
                }
            }
        }
    }
    let mut cursor: u64 = (rd32(c, ctx_addr) & (MD5_BLOCK_BYTES - 1)) as u64;
    if (count_left as i64) > 0 {
        let block = ctx_addr.wrapping_add(MD5_BLOCK);
        let mut byte = c.lbu(data_ptr);
        loop {
            let at = block.wrapping_add(cursor as u32);
            data_ptr = data_ptr.wrapping_add(1);
            cursor = sx((cursor as u32).wrapping_add(1));
            c.sb(at, byte);
            let count = rd32(c, ctx_addr).wrapping_add(1);
            let not_full = cursor != u64::from(MD5_BLOCK_BYTES);
            c.sw(ctx_addr.wrapping_add(MD5_COUNT), count as u64);
            if !not_full {
                call_full(c, CRYPT_MD5_TRANSFORM, [ctx, 0, 0, 0, 0, 0, 0, 0])?;
                cursor = 0;
            }
            count_left = sx((count_left as u32).wrapping_sub(1));
            if (count_left as i64) > 0 {
                byte = c.lbu(data_ptr);
                if event_due(c) {
                    deliver_event_here(c, MD5_UPDATE_COPY);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}

// --- CryptMD5_Final. --------------------------------------------------------------------------

/// `void CryptMD5_Final(ctx, u8* out, i64 size)` (0x3f31f8): pad the context with `0x80` and
/// zeros (transforming when the block fills), write the 64-bit bit length, transform, then
/// write the 16-byte digest: 16 raw bytes for `size == 16`, 32 hex digits plus NUL for
/// `size >= 33`, nothing for non-positive sizes, and the old zero-clear loop otherwise. The
/// old epilogue leaves 16 (`MD5_DIGEST_BYTES`) in `v0`.
pub fn crypt_md5_final(c: &mut Cpu, ctx: u64, out: u32, size: u64) -> R<u32> {
    let ctx_addr = ctx as u32;
    let mut out_ptr = out;
    let block = ctx_addr.wrapping_add(MD5_BLOCK);
    let mut a2: u64 = (rd32(c, ctx_addr) & (MD5_BLOCK_BYTES - 1)) as u64;
    let mut pad_byte: u64 = 0x80;
    let mut at = block.wrapping_add(a2 as u32);
    loop {
        c.sb(at, pad_byte);
        a2 = sx((a2 as u32).wrapping_add(1));
        let not_full = a2 != u64::from(MD5_BLOCK_BYTES);
        pad_byte = 0;
        if !not_full {
            call_full(c, CRYPT_MD5_TRANSFORM, [ctx, 0, 0, 0, 0, 0, 0, 0])?;
            a2 = 0;
        }
        let keep_padding = a2 != 0x38;
        at = block.wrapping_add(a2 as u32);
        if keep_padding {
            if event_due(c) {
                deliver_event_here(c, MD5_FINAL_PAD);
            }
        } else {
            break;
        }
    }

    let count_word = rd32(c, ctx_addr);
    let low_byte = c.lbu(ctx_addr) as u32;
    let length = ctx_addr.wrapping_add(MD5_LENGTH_FIELD);
    let a3 = count_word >> 29;
    let a2 = count_word >> 5;
    let a1 = count_word >> 13;
    let v1 = (low_byte << 3) & 0xffff_ffff;
    let v0 = count_word >> 21;
    c.sb(length.wrapping_add(5), 0);
    c.sb(length.wrapping_add(6), 0);
    c.sb(length.wrapping_add(7), 0);
    c.sb(length.wrapping_add(1), a2 as u64);
    c.sb(length.wrapping_add(4), a3 as u64);
    c.sb(length, v1 as u64);
    c.sb(length.wrapping_add(2), a1 as u64);
    c.sb(length.wrapping_add(3), v0 as u64);
    call_full(c, CRYPT_MD5_TRANSFORM, [ctx, 0, 0, 0, 0, 0, 0, 0])?;

    let as_hex = ((size as i64) < 33) as u64;
    let state_a = ctx_addr.wrapping_add(MD5_STATE_A);
    let a3b = as_hex;
    let mut a2b: u64 = 0;
    let mut word: u32 = 0;
    loop {
        let lane = (a2b as u32) & 3;
        let word_index = ((a2b as u32) as i32 >> 2) as u32;
        if lane == 0 {
            let at = state_a.wrapping_add(word_index.wrapping_shl(2));
            word = rd32(c, at);
        }
        if size == u64::from(MD5_DIGEST_BYTES) {
            c.sb(out_ptr, word as u64);
            out_ptr = out_ptr.wrapping_add(1);
            a2b = sx((a2b as u32).wrapping_add(1));
        } else if a3b != 0 {
            a2b = sx((a2b as u32).wrapping_add(1));
        } else {
            let gp = c.g[GP][0] as u32;
            let table = rd32(c, gp.wrapping_add(MD5_HEX_TABLE_GP));
            let hi_idx = (word >> 4) & 0xf;
            let hi = c.lbu(table.wrapping_add(hi_idx)) as u32;
            c.sb(out_ptr, hi as u64);
            out_ptr = out_ptr.wrapping_add(1);
            let gp = c.g[GP][0] as u32;
            let table = rd32(c, gp.wrapping_add(MD5_HEX_TABLE_GP));
            let lo_idx = word & 0xf;
            let lo = c.lbu(table.wrapping_add(lo_idx)) as u32;
            c.sb(out_ptr, lo as u64);
            out_ptr = out_ptr.wrapping_add(1);
            a2b = sx((a2b as u32).wrapping_add(1));
        }
        let more = (a2b as i64) < 16;
        word = (word as u32) >> 8;
        if more {
            if event_due(c) {
                deliver_event_here(c, MD5_FINAL_DIGEST);
            }
        } else {
            break;
        }
    }

    if as_hex == 0 {
        c.sb(out_ptr, 0);
    } else if size == u64::from(MD5_DIGEST_BYTES) {
        // 16 raw bytes were written.
    } else if (size as i64) <= 0 {
        // Nothing written for a non-positive size.
    } else {
        // The old body's clear loop for the remaining positive sizes below 33.
        loop {
            c.sb(out_ptr, 0);
            let more = (size as i64) > 0;
            out_ptr = out_ptr.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MD5_FINAL_CLEAR);
            }
        }
    }
    Ok(MD5_DIGEST_BYTES)
}

// --- Lobby_CipherInit. ------------------------------------------------------------------------

/// `void Lobby_CipherInit(LobbyCipherState* state, const char* key, i64 key_len, i64 rounds)`
/// (0x3f33b0): on the first call (gp flag) initialize the static cipher; if `rounds >= 0`
/// fill the permutation with `0xff` and reset the cursor/accumulator, otherwise negate
/// `rounds`; scan the key for its length when `key_len < 0`; then shuffle the permutation
/// `(rounds << 8)` times with the CRC table and the key.
pub fn lobby_cipher_init(c: &mut Cpu, state: u32, key: u32, key_len: u64, rounds: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(LOBBY_CIPHER_INITIALIZED_GP)) == 0 {
        c.sw(gp.wrapping_add(LOBBY_CIPHER_INITIALIZED_GP), 1);
        gcall(
            c,
            LOBBY_CIPHER_INIT,
            [
                LOBBY_CIPHER_STATIC_STATE,
                LOBBY_CIPHER_STATIC_KEY,
                0xffff_ffff,
                LOBBY_CIPHER_STATIC_ROUNDS,
            ],
        )?;
    }

    let mut s2 = rounds;
    if (s2 as i64) >= 0 {
        let mut t1: u64 = 0xff;
        let mut at = state.wrapping_add(0xff);
        loop {
            c.sb(at, t1);
            t1 = sx((t1 as u32).wrapping_sub(1));
            let more = (t1 as i64) >= 0;
            at = at.wrapping_sub(1);
            if more {
                if event_due(c) {
                    deliver_event_here(c, LOBBY_CIPHER_INIT_FILL);
                }
            } else {
                c.sb(state.wrapping_add(LOBBY_CIPHER_CURSOR), 0);
                c.sw(state.wrapping_add(LOBBY_CIPHER_ACCUMULATOR), 0);
                break;
            }
        }
    } else {
        s2 = sx(0u32.wrapping_sub(s2 as u32));
    }

    let mut s0 = key_len;
    if (s0 as i64) < 0 {
        let first = c.lbu(key);
        s0 = 0;
        if first != 0 {
            s0 = 1;
            loop {
                let at = key.wrapping_add(s0 as u32);
                let ch = c.lbu(at);
                if ch != 0 {
                    s0 = sx((s0 as u32).wrapping_add(1));
                    if event_due(c) {
                        deliver_event_here(c, LOBBY_CIPHER_INIT_KEY_LENGTH);
                    }
                } else {
                    break;
                }
            }
        }
    }

    if (s0 as i64) > 0 {
        let t2 = sx((s2 as u32) << 8);
        let mut a1: u32 = 0;
        let mut t1: u64 = 0;
        if (t2 as i64) > 0 {
            loop {
                let old_t1 = t1;
                let rem = div_rem(old_t1 as u32, s0 as u32);
                let a0 = a1 & 0xff;
                let slot = state.wrapping_add((old_t1 as u32) & LOBBY_CIPHER_MASK);
                a1 >>= 8;
                let a3 = c.lbu(slot) as u32;
                t1 = sx((old_t1 as u32).wrapping_add(1));
                let key_byte = c.lbu(key.wrapping_add(rem)) as u32;
                let idx1 = (a0 ^ key_byte)
                    .wrapping_shl(2)
                    .wrapping_add(LOBBY_CIPHER_CRC_TABLE);
                a1 ^= rd32(c, idx1);
                let v0 = (a1 & 0xff) ^ a3;
                a1 >>= 8;
                let idx2 = v0.wrapping_shl(2).wrapping_add(LOBBY_CIPHER_CRC_TABLE);
                a1 ^= rd32(c, idx2);
                let at = state.wrapping_add(a1 & 0xff);
                let v0b = c.lbu(at) as u32;
                c.sb(slot, v0b as u64);
                c.sb(at, a3 as u64);
                if (t1 as i64) < (t2 as i64) {
                    if event_due(c) {
                        deliver_event_here(c, LOBBY_CIPHER_INIT_SHUFFLE);
                    }
                } else {
                    break;
                }
            }
        }
    }
    Ok(())
}

// --- Lobby_CipherApply. -----------------------------------------------------------------------

/// `void Lobby_CipherApply(LobbyCipherState* state, u8* buf, i64 len)` (0x3f3530): XOR `len`
/// bytes of `buf` with the cipher stream, advancing the cursor and accumulator through the
/// CRC table and swapping the two permutation bytes each round; save cursor/accumulator.
pub fn lobby_cipher_apply(c: &mut Cpu, state: u32, buf: u32, len: u64) -> R<()> {
    let mut remaining = len;
    let mut cursor = c.lbu(state.wrapping_add(LOBBY_CIPHER_CURSOR)) as u32;
    let mut accumulator = rd32(c, state.wrapping_add(LOBBY_CIPHER_ACCUMULATOR));
    let mut at = buf;
    if (remaining as i64) > 0 {
        loop {
            let old_cursor = cursor;
            let acc_low = accumulator & 0xff;
            let old_slot = state.wrapping_add(old_cursor);
            accumulator >>= 8;
            let old_byte = c.lbu(old_slot) as u32;
            cursor = (old_cursor.wrapping_add(1)) & LOBBY_CIPHER_MASK;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let new_slot = state.wrapping_add(cursor);
            let new_byte = c.lbu(new_slot) as u32;
            let idx = (acc_low ^ old_byte)
                .wrapping_shl(2)
                .wrapping_add(LOBBY_CIPHER_CRC_TABLE);
            accumulator ^= rd32(c, idx);
            let acc_slot = state.wrapping_add(accumulator & 0xff);
            let acc_byte = c.lbu(acc_slot) as u32;
            c.sb(new_slot, acc_byte as u64);
            let diff = (new_byte.wrapping_sub(acc_byte)) & LOBBY_CIPHER_MASK;
            c.sb(acc_slot, new_byte as u64);
            let key_slot = state.wrapping_add(diff);
            let input = c.lbu(at) as u32;
            let key_byte = c.lbu(key_slot) as u32;
            c.sb(at, (input ^ key_byte) as u64);
            let more = (remaining as i64) > 0;
            at = at.wrapping_add(1);
            if more {
                if event_due(c) {
                    deliver_event_here(c, LOBBY_CIPHER_APPLY_BYTE);
                }
            } else {
                break;
            }
        }
    }
    c.sw(
        state.wrapping_add(LOBBY_CIPHER_ACCUMULATOR),
        accumulator as u64,
    );
    c.sb(state.wrapping_add(LOBBY_CIPHER_CURSOR), cursor as u64);
    Ok(())
}

// --- SocketLookup_Done. -----------------------------------------------------------------------

/// `i64 SocketLookup_Done(SocketLookup* lookup)` (0x3f3860): submit the `name.done` RPC with
/// the lookup object as the reply output; if the status word is positive, also submit
/// `name.addr` with the object's address field as the reply output; return the status word.
pub fn socket_lookup_done(c: &mut Cpu, lookup: u32) -> R<u64> {
    with_stack(c, 0x60, |c, base| {
        let remote = c.lw(lookup.wrapping_add(LOOKUP_REMOTE_HANDLE));
        gcall(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [LOOKUP_RPC_DONE_DESC, RPC_SERVICE_NAME, RPC_LOOKUP_DONE],
        )?;
        c.sw(base, 1);
        c.sw(base.wrapping_add(8), lookup as u64);
        call_full(
            c,
            DIRTY_RPC_CALL,
            [LOOKUP_RPC_DONE_DESC as u64, 1, remote, 0, 0, 0, 0, 0],
        )?;
        let status = c.lw(lookup.wrapping_add(LOOKUP_STATUS));
        if (status as i64) > 0 {
            gcall(
                c,
                DIRTY_RPC_INIT_REQUEST,
                [LOOKUP_RPC_DONE_DESC, RPC_SERVICE_NAME, RPC_LOOKUP_ADDRESS],
            )?;
            let reply = lookup.wrapping_add(LOOKUP_ADDRESS);
            c.sw(base, 1);
            c.sw(base.wrapping_add(8), reply as u64);
            call_full(
                c,
                DIRTY_RPC_CALL,
                [LOOKUP_RPC_DONE_DESC as u64, 1, remote, 0, 0, 0, 0, 0],
            )?;
        }
        Ok(c.lw(lookup.wrapping_add(LOOKUP_STATUS)))
    })
}

// --- SocketLookup_Free. -----------------------------------------------------------------------

/// `void SocketLookup_Free(SocketLookup* lookup)` (0x3f3940): submit the `name.free` RPC with
/// the object's remote handle, then free the local object through `Net_RpcFree`.
pub fn socket_lookup_free(c: &mut Cpu, lookup: u64) -> R<()> {
    let lookup_addr = lookup as u32;
    with_stack(c, 0x50, |c, base| {
        let remote = c.lw(lookup_addr.wrapping_add(LOOKUP_REMOTE_HANDLE));
        gcall(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [LOOKUP_RPC_FREE_DESC, RPC_SERVICE_NAME, RPC_LOOKUP_FREE],
        )?;
        c.sw(base, 0);
        c.sw(base.wrapping_add(8), 0);
        call_full(
            c,
            DIRTY_RPC_CALL,
            [LOOKUP_RPC_FREE_DESC as u64, 1, remote, 0, 0, 0, 0, 0],
        )?;
        call_full(c, NET_RPC_FREE, [lookup, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- SocketLookup_Create. ---------------------------------------------------------------------

/// `SocketLookup* SocketLookup_Create(const char* host, int service)` (0x3f39c8): allocate
/// and clear a `0x5c`-byte lookup object, store its done/free callbacks, initialize the
/// `name.look` RPC request and submit it (`DirtyRpc_Call(request, 1, 0, service, host, -1,
/// 0, 0)` with the `&lookup->remote_handle` stack reply pointer). The allocation result is
/// returned whole; the host/service lanes are forwarded whole to `DirtyRpc_Call`.
pub fn socket_lookup_create(c: &mut Cpu, host: u64, service: u64) -> R<u64> {
    with_stack(c, 0x60, |c, base| {
        let lookup = call_full(
            c,
            NET_RPC_ALLOC,
            [u64::from(LOOKUP_SIZE), 0, 0, 0, 0, 0, 0, 0],
        )?;
        if lookup == 0 {
            return Ok(0);
        }
        call_full(
            c,
            MEMSET,
            [lookup, 0, u64::from(LOOKUP_SIZE), 0, 0, 0, 0, 0],
        )?;
        let lookup_addr = lookup as u32;
        let remote_ptr = lookup_addr.wrapping_add(LOOKUP_REMOTE_HANDLE);
        c.sw(
            lookup_addr.wrapping_add(LOOKUP_DONE_CALLBACK),
            u64::from(LOOKUP_DONE_ADDR),
        );
        c.sw(
            lookup_addr.wrapping_add(LOOKUP_FREE_CALLBACK),
            u64::from(LOOKUP_FREE_ADDR),
        );
        gcall(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [LOOKUP_RPC_CREATE_DESC, RPC_SERVICE_NAME, RPC_LOOKUP_CREATE],
        )?;
        c.sw(base, 1);
        c.sw(base.wrapping_add(8), u64::from(remote_ptr));
        call_full(
            c,
            DIRTY_RPC_CALL,
            [
                u64::from(LOOKUP_RPC_CREATE_DESC),
                1,
                0,
                service,
                host,
                u64::MAX,
                0,
                0,
            ],
        )?;
        Ok(lookup)
    })
}

// --- SocketLookup. ----------------------------------------------------------------------------

/// `SocketLookup* SocketLookup(host, service)` (0x3f3a98): forwarding wrapper around
/// `SocketLookup_Create`; the returned pointer is kept whole.
pub fn socket_lookup(c: &mut Cpu, host: u64, service: u64) -> R<u64> {
    call_full(c, SOCKET_LOOKUP_CREATE, [host, service, 0, 0, 0, 0, 0, 0])
}

// --- SocketLookupSync. ------------------------------------------------------------------------

/// `u32 SocketLookupSync(host, service)` (0x3f3ab8): create a lookup and poll its done
/// callback (`done(lookup)`) until it answers nonzero, then call the free callback, and
/// return the address field read just before that free call.
pub fn socket_lookup_sync(c: &mut Cpu, host: u64, service: u64) -> R<u64> {
    let lookup = call_full(c, SOCKET_LOOKUP_CREATE, [host, service, 0, 0, 0, 0, 0, 0])?;
    if lookup == 0 {
        return Ok(0);
    }
    let lookup_addr = lookup as u32;
    let mut done_cb = rd32(c, lookup_addr.wrapping_add(LOOKUP_DONE_CALLBACK));
    loop {
        let answer = call_full(c, done_cb, [lookup, 0, 0, 0, 0, 0, 0, 0])?;
        if answer == 0 {
            done_cb = rd32(c, lookup_addr.wrapping_add(LOOKUP_DONE_CALLBACK));
            if event_due(c) {
                deliver_event_here(c, LOOKUP_SYNC_HEAD);
            }
        } else {
            let free_cb = rd32(c, lookup_addr.wrapping_add(LOOKUP_FREE_CALLBACK));
            let address = c.lw(lookup_addr.wrapping_add(LOOKUP_ADDRESS));
            call_full(c, free_cb, [lookup, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(address);
        }
    }
}

// --- DirtyRpc_InitRequest (owned core). --------------------------------------------------------

/// `int DirtyRpc_InitRequest(handle, module, func)` (0x3f4c98, `NetLib_resolveService`): resolve
/// the IOP service named by the two tags into the 16-byte `handle` record (index, module tag,
/// function tag, IOP id), caching it. Returns 0 when the record already names that service and
/// its cached directory entry still matches, 1 when the directory lists it, -1 when it does not
/// (the record is then cleared). Owned core: the typed `NetConn*` callers fill their request
/// records with it instead of through the register-level body, which stays installed for the
/// callers that have not been rewritten.
pub(crate) fn dirty_rpc_init_request(c: &mut Cpu, handle: u32, module: u32, func: u32) -> i32 {
    let state = DIRTY_RPC_STATE;
    if module == rd32(c, handle.wrapping_add(RPC_HANDLE_MODULE))
        && func == rd32(c, handle.wrapping_add(RPC_HANDLE_FUNC))
    {
        let index = rd32(c, handle.wrapping_add(RPC_HANDLE_INDEX)) as i32;
        if (0..RPC_DIRECTORY_CACHED_ENTRIES).contains(&index) {
            let directory = rd32(c, state.wrapping_add(RPC_DIRECTORY_BEGIN));
            let entry = directory.wrapping_add((index as u32) << 4);
            if rd32(c, entry.wrapping_add(RPC_HANDLE_ID))
                == rd32(c, handle.wrapping_add(RPC_HANDLE_ID))
                && rd32(c, entry.wrapping_add(RPC_HANDLE_MODULE)) == module
            {
                return 0;
            }
        }
    }
    c.sw(handle.wrapping_add(RPC_HANDLE_FUNC), func as u64);
    c.sw(handle.wrapping_add(RPC_HANDLE_MODULE), module as u64);
    let mut entry = rd32(c, state.wrapping_add(RPC_DIRECTORY_BEGIN));
    let end = rd32(c, state.wrapping_add(RPC_DIRECTORY_END));
    while entry != end {
        if rd32(c, entry.wrapping_add(RPC_HANDLE_MODULE)) == module
            && rd32(c, entry.wrapping_add(RPC_HANDLE_FUNC)) == func
        {
            let index = c.lw(entry.wrapping_add(RPC_HANDLE_INDEX));
            c.sw(handle.wrapping_add(RPC_HANDLE_INDEX), index);
            let id = c.lw(entry.wrapping_add(RPC_HANDLE_ID));
            c.sw(handle.wrapping_add(RPC_HANDLE_ID), id);
            return 1;
        }
        entry = entry.wrapping_add(RPC_ENTRY_SIZE);
    }
    c.sw(handle.wrapping_add(RPC_HANDLE_ID), 0);
    c.sw(handle.wrapping_add(RPC_HANDLE_INDEX), 0);
    -1
}

// --- Lobby_EncryptString. ---------------------------------------------------------------------

/// `int Lobby_EncryptString(char* out, i64 n, const char* in, const char* key, i64 key_len,
/// i64 rounds)` (0x3f35d0): write up to `n - 1` characters of printable text derived from `in`
/// (or from the shared cipher's own stream once `in` runs out) shifted by the keystream of a
/// context seeded from `key`, then a NUL when `n > 0`. The context, the stream byte and the
/// character byte are a lent frame for the typed cipher; the shared state (`0x0051eef8`) is
/// stirred with the key and the paranoid key first, as the old body did.
pub fn lobby_encrypt_string(
    c: &mut Cpu,
    out: u32,
    n: u64,
    input: u32,
    key: u32,
    key_len: u64,
    rounds: u64,
) -> R<()> {
    with_stack(c, LOBBY_CIPHER_FRAME, |c, frame| {
        let ch_at = frame.wrapping_add(LOBBY_CIPHER_CHAR);
        let stream_at = frame.wrapping_add(LOBBY_CIPHER_STREAM);
        let shared = LOBBY_CIPHER_STATIC_STATE;
        c.sb(stream_at, 0);
        // The old body read an uninitialised character byte when `in` was null on the first
        // round: start it at 0.
        c.sb(ch_at, 0);
        lobby_cipher_init(c, frame, key, key_len, rounds)?;
        let negated = sx(0u32.wrapping_sub(rounds as u32));
        lobby_cipher_init(c, shared, key, key_len, negated)?;
        lobby_cipher_init(c, shared, LOBBY_CIPHER_PARANOID_KEY, u64::MAX, u64::MAX)?;
        let mut remaining = n;
        let mut input = input;
        let mut out = out;
        if (remaining as i64) >= 2 {
            loop {
                if input != 0 {
                    let byte = c.lbu(input);
                    input = input.wrapping_add(1);
                    c.sb(ch_at, byte);
                    if byte == 0 {
                        input = 0;
                    }
                } else {
                    lobby_cipher_apply(c, shared, ch_at, 1)?;
                    let stream = (c.lbu(ch_at) as u32 & 0x3f).wrapping_add(0x20);
                    c.sb(ch_at, stream as u64);
                }
                let ch = c.lbu(ch_at) as u32;
                if !(sx(ch.wrapping_sub(0x20)) < 0x5f) {
                    c.sb(ch_at, 0x7f);
                }
                remaining = sx((remaining as u32).wrapping_sub(1));
                lobby_cipher_apply(c, frame, stream_at, 1)?;
                let stream = c.lbu(stream_at) as u32;
                let ch = c.lbu(ch_at) as u32;
                let shifted = ch.wrapping_add((stream % 0x60).wrapping_add(0x40));
                let enc = ((shifted as i32) % 0x60) as u32;
                c.sb(out, enc.wrapping_add(0x20) as u64);
                let last = (remaining as i64) < 2;
                out = out.wrapping_add(1);
                if last {
                    break;
                }
            }
        }
        if (remaining as i64) > 0 {
            c.sb(out, 0);
        }
        Ok(())
    })
}

// --- Lobby_DecryptString. ---------------------------------------------------------------------

/// `int Lobby_DecryptString(char* out, i64 n, const char* in, const char* key, i64 key_len,
/// i64 rounds)` (0x3f3748): the inverse of `Lobby_EncryptString`: decode `in` into at most
/// `n - 1` characters, stopping at the input's NUL or at a decoded 0x7f, then a NUL when the
/// scan stopped short of `n`. The cipher context and the stream byte are a lent frame for the
/// typed cipher.
pub fn lobby_decrypt_string(
    c: &mut Cpu,
    out: u32,
    n: u64,
    input: u32,
    key: u32,
    key_len: u64,
    rounds: u64,
) -> R<()> {
    with_stack(c, LOBBY_CIPHER_FRAME, |c, frame| {
        let stream_at = frame.wrapping_add(LOBBY_CIPHER_CHAR);
        c.sb(stream_at, 0);
        lobby_cipher_init(c, frame, key, key_len, rounds)?;
        let limit = sx((n as u32).wrapping_sub(1));
        let mut out = out;
        let mut index: u64 = 0;
        let terminate;
        if (limit as i64) <= 0 {
            terminate = (index as i64) < (n as i64);
        } else {
            let mut current = c.lbu(input) as u32;
            index = 1;
            if current != 0 {
                loop {
                    lobby_cipher_apply(c, frame, stream_at, 1)?;
                    let stream = c.lbu(stream_at) as u32;
                    let shift = (stream % 0x60).wrapping_sub(0x40);
                    let diff = current.wrapping_sub(shift);
                    let decoded = (((diff as i32) % 0x60) as u32).wrapping_add(0x20);
                    c.sb(out, decoded as u64);
                    if ((decoded << 24) as i32 >> 24) == 0x7f {
                        break;
                    }
                    let more = (index as i64) < (limit as i64);
                    out = out.wrapping_add(1);
                    if !more {
                        break;
                    }
                    current = c.lbu(input.wrapping_add(index as u32)) as u32;
                    index = sx((index as u32).wrapping_add(1));
                    if current == 0 {
                        break;
                    }
                }
            }
            terminate = (index as i64) < (n as i64);
        }
        if terminate {
            c.sb(out, 0);
        }
        Ok(())
    })
}

// --- NetConnStartup. --------------------------------------------------------------------------

/// `int NetConnStartup(const void* params)` (0x3f3b18): -1 when the connection layer is already
/// open; otherwise start the DirtyRpc queue if it is not running, resolve `netw.crea` and send
/// the startup parameters (the answer goes to the module-id word in gp), then mark it open.
/// The request record is filled by [`dirty_rpc_init_request`]; the two outgoing stack words of
/// `DirtyRpc_Call` (blocking completion, pointer to the module-id word) are a lent frame.
pub fn net_conn_startup(c: &mut Cpu, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(NET_CONN_OPEN_GP)) != 0 {
        return Ok(u64::MAX);
    }
    with_stack(c, 0x50, |c, base| {
        let started = call_full(c, DIRTY_RPC_IS_STARTED, [params, 0, 0, 0, 0, 0, 0, 0])?;
        if (started as i64) <= 0 {
            call_full(c, DIRTY_RPC_STARTUP, [0; 8])?;
            call_full(c, DIRTY_RPC_INIT_IOP, [0; 8])?;
        }
        let request = base.wrapping_add(0x10);
        dirty_rpc_init_request(c, request, NET_RPC_SERVICE, NET_RPC_CREATE);
        let module_slot = gp.wrapping_add(NET_CONN_MODULE_GP);
        c.sw(base.wrapping_add(8), module_slot as u64);
        c.sw(base, 1);
        call_full(
            c,
            DIRTY_RPC_CALL,
            [
                request as u64,
                1,
                0,
                NET_RPC_STARTUP_TAG as u64,
                params,
                u64::MAX,
                0,
                0,
            ],
        )?;
        c.sw(gp.wrapping_add(NET_CONN_OPEN_GP), 1);
        Ok(0)
    })
}

// --- NetConnQuery. ----------------------------------------------------------------------------

/// `int NetConnQuery(void* self, void* config_list, int max_configs)` (0x3f3bc8): resolve
/// `netw.list`, send it with the output list (`max_configs << 8` bytes) and return the reply
/// word. The reply word and the two outgoing stack words are the lent frame of the
/// `DirtyRpc_Call` boundary; the request record is owned by [`dirty_rpc_init_request`].
pub fn net_conn_query(c: &mut Cpu, this: u64, config_list: u64, max_configs: u64) -> R<u64> {
    with_stack(c, 0x70, |c, base| {
        let request = base.wrapping_add(0x10);
        let reply = base.wrapping_add(0x20);
        dirty_rpc_init_request(c, request, NET_RPC_SERVICE, NET_RPC_LIST);
        let gp = c.g[GP][0] as u32;
        let module = c.lw(gp.wrapping_add(NET_CONN_MODULE_GP));
        c.sw(base, 1);
        c.sw(base.wrapping_add(8), reply as u64);
        call_full(
            c,
            DIRTY_RPC_CALL,
            [
                request as u64,
                5,
                module,
                0,
                this,
                u64::MAX,
                config_list,
                sx((max_configs as u32) << 8),
            ],
        )?;
        Ok(c.lw(reply))
    })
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

fn a_crypt_md5_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = crypt_md5_init(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_crypt_md5_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crypt_md5_update(c, arg64(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_crypt_md5_final(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crypt_md5_final(c, arg64(c, 0), arg(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_lobby_cipher_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_cipher_init(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_lobby_cipher_apply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_cipher_apply(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_socket_lookup_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = socket_lookup_done(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_socket_lookup_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = socket_lookup_free(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_socket_lookup_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = socket_lookup_create(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_socket_lookup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = socket_lookup(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_socket_lookup_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = socket_lookup_sync(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_encrypt_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_encrypt_string(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_zero(c, ra, r);
}

fn a_lobby_decrypt_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_decrypt_string(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_zero(c, ra, r);
}

fn a_net_conn_startup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_conn_startup(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_net_conn_query(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_conn_query(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// Leave with `v0 = 0` (the string functions answer 0).
fn done_zero(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_30f0, a_crypt_md5_init, "CryptMD5_Init"),
    (0x003f_3128, a_crypt_md5_update, "CryptMD5_Update"),
    (0x003f_31f8, a_crypt_md5_final, "CryptMD5_Final"),
    (0x003f_33b0, a_lobby_cipher_init, "Lobby_CipherInit"),
    (0x003f_3530, a_lobby_cipher_apply, "Lobby_CipherApply"),
    (0x003f_35d0, a_lobby_encrypt_string, "Lobby_EncryptString"),
    (0x003f_3748, a_lobby_decrypt_string, "Lobby_DecryptString"),
    (0x003f_3860, a_socket_lookup_done, "SocketLookup_Done"),
    (0x003f_3940, a_socket_lookup_free, "SocketLookup_Free"),
    (0x003f_39c8, a_socket_lookup_create, "SocketLookup_Create"),
    (0x003f_3a98, a_socket_lookup, "SocketLookup"),
    (0x003f_3ab8, a_socket_lookup_sync, "SocketLookupSync"),
    (0x003f_3b18, a_net_conn_startup, "NetConnStartup"),
    (0x003f_3bc8, a_net_conn_query, "NetConnQuery"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyutil_5`).
    const GATE: u32 = DATA + 0x2860;
    const MAGIC: u32 = 0x5e21_0017;

    // Result/configuration/journal words: DATA + 0x10000 .. 0x12000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC: u32 = 0x00;
    const CFG_LOOKUP: u32 = 0x08;
    const CFG_DONE_LEFT: u32 = 0x10;
    const CFG_FREE_MUTATE: u32 = 0x14;
    /// Run the real `DirtyRpc_InitRequest` / `Lobby_CipherInit` bodies instead of the journalling
    /// fakes (the n47 `Lobby_*String` / `NetConn*` tests, whose typed sides fold them in).
    const CFG_REAL: u32 = 0x18;
    const CFG_STARTED: u32 = 0x1c;
    const CFG_REPLY: u32 = 0x20;
    const CFG_WRITE_REPLY: u32 = 0x24;

    const JOURNAL: u32 = DATA + 0x11000;
    const J_CALL_COUNT: u32 = JOURNAL;
    const J_CALL_LOG: u32 = JOURNAL + 0x10;
    const J_XFORM_COUNT: u32 = JOURNAL + 0x400;
    const J_XFORM_A0: u32 = JOURNAL + 0x410;
    const J_CIPHER_COUNT: u32 = JOURNAL + 0x500;
    const J_CIPHER_LOG: u32 = JOURNAL + 0x510;
    const J_CREATE_COUNT: u32 = JOURNAL + 0x600;
    const J_CREATE_LOG: u32 = JOURNAL + 0x610;
    const J_DONE_COUNT: u32 = JOURNAL + 0x700;
    const J_DONE_LOG: u32 = JOURNAL + 0x710;
    const J_FREE_CB_COUNT: u32 = JOURNAL + 0x800;
    const J_FREE_CB_LOG: u32 = JOURNAL + 0x810;
    const J_NET_FREE_COUNT: u32 = JOURNAL + 0x900;
    const J_NET_FREE_LOG: u32 = JOURNAL + 0x910;
    const J_MEMSET_A0: u32 = JOURNAL + 0xa00;

    // Fixture objects: DATA + 0x20000 .. 0x34000.
    const OBJ: u32 = DATA + 0x20000;
    const AUX: u32 = DATA + 0x24000;
    const OUT: u32 = DATA + 0x21000;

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

    fn answer_u64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn next_journal(c: &mut Cpu, count_at: u32, log: u32, stride: u32, slots: u32) -> u32 {
        let n = c.bus.read32(count_at);
        c.bus.write32(count_at, n.wrapping_add(1));
        log + stride * (n % slots)
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_crypt_md5_transform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crypt_md5_transform),
                ssx3_ee::s14::f_003f2220__generated,
            );
        }
        let slot = next_journal(c, J_XFORM_COUNT, J_XFORM_A0, 8, 8);
        c.bus.write64(slot, c.g[A0][0]);
        answer(c, 0);
    }

    fn fake_lobby_cipher_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_cipher_init),
                ssx3_ee::s14::f_003f33b0__generated,
            );
        }
        if c.bus.read32(CFG + CFG_REAL) != 0 {
            return ssx3_ee::s14::f_003f33b0__generated(c);
        }
        let base = next_journal(c, J_CIPHER_COUNT, J_CIPHER_LOG, 0x20, 4);
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, c.g[r][0]);
        }
        answer(c, 0);
    }

    fn fake_dirty_rpc_init_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_init_request),
                ssx3_ee::s14::f_003f4c98__generated,
            );
        }
        if c.bus.read32(CFG + CFG_REAL) != 0 {
            return ssx3_ee::s14::f_003f4c98__generated(c);
        }
        answer(c, 0);
    }

    fn fake_dirty_rpc_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_call),
                ssx3_ee::s14::f_003f4c68__generated,
            );
        }
        let base = next_journal(c, J_CALL_COUNT, J_CALL_LOG, 0x80, 8);
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, c.g[r][0]);
        }
        let sp = c.g[SP][0] as u32;
        let arg0 = c.bus.read32(sp);
        let arg1 = c.bus.read32(sp.wrapping_add(8));
        c.bus.write32(base + 0x40, arg0);
        c.bus.write32(base + 0x44, arg1);
        if c.bus.read32(CFG + CFG_WRITE_REPLY) != 0 && arg0 == 1 && arg1 != 0 {
            let reply = c.bus.read32(CFG + CFG_REPLY);
            c.sw(arg1, reply as u64);
        }
        answer(c, 0);
    }

    fn fake_dirty_rpc_is_started(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_is_started),
                ssx3_ee::s14::f_003f5470__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_STARTED);
        answer(c, v);
    }

    fn fake_dirty_rpc_startup(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_startup),
                ssx3_ee::s14::f_003f5000__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_dirty_rpc_init_iop(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_init_iop),
                ssx3_ee::s14::f_003f4d68__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_net_rpc_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_rpc_alloc),
                ssx3_ee::s06::f_00256bb0__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_ALLOC);
        answer_u64(c, v);
    }

    fn fake_net_rpc_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_rpc_free),
                ssx3_ee::s06::f_00256bd8__generated,
            );
        }
        let slot = next_journal(c, J_NET_FREE_COUNT, J_NET_FREE_LOG, 8, 4);
        c.bus.write64(slot, c.g[A0][0]);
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
        c.bus.write64(J_MEMSET_A0, c.g[A0][0]);
        let dst = c.g[A0][0] as u32;
        let val = (c.g[A1][0] as u32) as u8;
        let n = (c.g[A2][0] as u32).min(0x2000);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, dst);
    }

    fn fake_socket_lookup_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_socket_lookup_create),
                ssx3_ee::s14::f_003f39c8__generated,
            );
        }
        let base = next_journal(c, J_CREATE_COUNT, J_CREATE_LOG, 0x10, 4);
        c.bus.write64(base, c.g[A0][0]);
        c.bus.write64(base + 8, c.g[A1][0]);
        let v = c.bus.read64(CFG + CFG_LOOKUP);
        answer_u64(c, v);
    }

    fn fake_socket_lookup_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_socket_lookup_done),
                ssx3_ee::s14::f_003f3860__generated,
            );
        }
        let slot = next_journal(c, J_DONE_COUNT, J_DONE_LOG, 8, 8);
        c.bus.write64(slot, c.g[A0][0]);
        let left = c.bus.read32(CFG + CFG_DONE_LEFT);
        if left != 0 {
            c.bus.write32(CFG + CFG_DONE_LEFT, left - 1);
            answer(c, 0);
        } else {
            answer(c, 1);
        }
    }

    fn fake_socket_lookup_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_socket_lookup_free),
                ssx3_ee::s14::f_003f3940__generated,
            );
        }
        let slot = next_journal(c, J_FREE_CB_COUNT, J_FREE_CB_LOG, 8, 4);
        c.bus.write64(slot, c.g[A0][0]);
        let lookup = c.g[A0][0] as u32;
        let new_addr = c.bus.read32(CFG + CFG_FREE_MUTATE);
        c.bus.write32(lookup.wrapping_add(LOOKUP_ADDRESS), new_addr);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F2220),
                fake_crypt_md5_transform,
                prev_cell(fake_crypt_md5_transform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F33B0),
                fake_lobby_cipher_init,
                prev_cell(fake_lobby_cipher_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C98),
                fake_dirty_rpc_init_request,
                prev_cell(fake_dirty_rpc_init_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C68),
                fake_dirty_rpc_call,
                prev_cell(fake_dirty_rpc_call),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5470),
                fake_dirty_rpc_is_started,
                prev_cell(fake_dirty_rpc_is_started),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5000),
                fake_dirty_rpc_startup,
                prev_cell(fake_dirty_rpc_startup),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4D68),
                fake_dirty_rpc_init_iop,
                prev_cell(fake_dirty_rpc_init_iop),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256BB0),
                fake_net_rpc_alloc,
                prev_cell(fake_net_rpc_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256BD8),
                fake_net_rpc_free,
                prev_cell(fake_net_rpc_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F39C8),
                fake_socket_lookup_create,
                prev_cell(fake_socket_lookup_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3860),
                fake_socket_lookup_done,
                prev_cell(fake_socket_lookup_done),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3940),
                fake_socket_lookup_free,
                prev_cell(fake_socket_lookup_free),
            );
        });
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
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The typed side calls the cipher, the request-record core and nothing else the old body
    /// called: drop those entries (they ran real code on the old side) from the comparison.
    fn map_native(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003f_33b0 | 0x003f_3530 | 0x003f_4c98 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// `run` for the n47 functions: the old body's cipher and request-record callees run their
    /// real code and are folded into the typed side.
    fn run_native(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                put32(c, CFG + CFG_REAL, 1);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            map_native,
            &[],
        );
    }

    macro_rules! v0_pair {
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

    // --- CryptMD5_Init. -----------------------------------------------------------------------
    // Leaf: writes the four seed words and the zero count at the context pointer; returns the
    // initial D word in v0.

    v0_pair!(
        old_md5_init,
        new_md5_init,
        ssx3_ee::s14::f_003f30f0__generated,
        a_crypt_md5_init
    );

    #[test]
    fn crypt_md5_init_boundary() {
        const CTX: u32 = OBJ;
        run_leaf(
            old_md5_init,
            new_md5_init,
            0x003f_30f0,
            16,
            &|c, r, seed| {
                fill(c, r, CTX, 0x20 / 4);
                if seed % 2 == 0 {
                    c.g[A0][0] = sx(CTX);
                } else {
                    c.g[A0][0] = (0x0000_0002u64 << 32) | CTX as u64;
                }
            },
        );
    }

    // --- CryptMD5_Update. ---------------------------------------------------------------------
    // Branches: negative length scan with empty string (no copy), short string copying without
    // a block fill, strings and explicit counts that fill the 64-byte block and call the
    // transform, explicit zero length, noncanonical 64-bit length, and a nonzero high half of
    // the context pointer forwarded whole to the transform.

    #[test]
    fn crypt_md5_update_boundary() {
        const CTX: u32 = OBJ;
        const DATA_BUF: u32 = AUX;
        const CASES: [(bool, u64, u32, u32); 12] = [
            (true, u64::MAX, 0, 0),
            (true, u64::MAX, 1, 63),
            (true, u64::MAX - 1, 5, 60),
            (true, 0xffff_ffff_0000_0000, 64, 0),
            (false, 0, 0, 0),
            (false, 1, 0, 63),
            (false, 5, 0, 61),
            (false, 8, 0, 60),
            (false, 5, 0, 10),
            (false, 3, 0, 63),
            (false, 0x0000_0001_0000_0002, 0, 63),
            (false, 2, 0, 63),
        ];
        run(
            ssx3_ee::s14::f_003f3128__generated,
            a_crypt_md5_update,
            0x003f_3128,
            120,
            &|c, r, seed| {
                fill(c, r, CTX, 0x200 / 4);
                fill(c, r, DATA_BUF, 0x100 / 4);
                let (scan, len, str_len, cursor) = CASES[(seed % 12) as usize];
                put32(c, CTX + MD5_COUNT, cursor);
                if scan {
                    for i in 0..str_len {
                        c.bus.write8(DATA_BUF + i, b'a' + (i % 20) as u8);
                    }
                    c.bus.write8(DATA_BUF + str_len, 0);
                }
                let ctx = if seed % 3 == 0 {
                    (0x0000_0003u64 << 32) | CTX as u64
                } else {
                    CTX as u64
                };
                c.g[A0][0] = ctx;
                c.g[A1][0] = sx(DATA_BUF);
                c.g[A2][0] = len;
            },
        );
    }

    // --- CryptMD5_Final. ----------------------------------------------------------------------
    // Branches: padding with and without a block transform (counts spanning 55..63),
    // transform after the length field, 16-byte binary output, >=33-byte hex output with NUL,
    // non-positive size writing nothing, noncanonical size high word, and a noncanonical
    // context pointer forwarded whole. Positive sizes below 33 other than 16 are left out
    // because the old body's clear loop never terminates for them.

    v0_pair!(
        old_md5_final,
        new_md5_final,
        ssx3_ee::s14::f_003f31f8__generated,
        a_crypt_md5_final
    );

    #[test]
    fn crypt_md5_final_boundary() {
        const CTX: u32 = OBJ;
        const SIZES: [u64; 12] = [
            16,
            33,
            34,
            64,
            100,
            0,
            u64::MAX,
            0xffff_ffff_ffff_ff00,
            0x0000_0001_0000_0001,
            0x0000_0000_0000_0010,
            0x0000_0000_ffff_ffff,
            40,
        ];
        const COUNTS: [u32; 12] = [
            0,
            55,
            56,
            63,
            64,
            119,
            120,
            0xffff_ffff,
            0x1234_5678,
            0x8000_0000,
            0x0000_0038,
            0x0000_003f,
        ];
        run(
            old_md5_final,
            new_md5_final,
            0x003f_31f8,
            120,
            &|c, r, seed| {
                elf_image(c);
                fill(c, r, CTX, 0x200 / 4);
                fill(c, r, OUT, 0x80 / 4);
                let count = COUNTS[(seed % 12) as usize];
                put32(c, CTX + MD5_COUNT, count);
                let size = SIZES[((seed / 10) % 12) as usize];
                let ctx = if seed % 4 == 0 {
                    (0x0000_0002u64 << 32) | CTX as u64
                } else {
                    CTX as u64
                };
                c.g[A0][0] = ctx;
                c.g[A1][0] = sx(OUT);
                c.g[A2][0] = size;
            },
        );
    }

    // --- Lobby_CipherInit. --------------------------------------------------------------------
    // Branches: gp initialized flag set and clear (recursive static init call), rounds >= 0
    // (fill permutation and reset cursor/accumulator) and rounds < 0 (negate, skip fill),
    // key_len scanned from the string (empty and nonempty), zero and positive explicit key
    // lengths, shuffle iteration counts 0, 256 and 512, and noncanonical high words.

    #[test]
    fn lobby_cipher_init_boundary() {
        const STATE: u32 = OBJ;
        const KEY: u32 = AUX;
        const KEY_LENS: [u64; 6] = [
            0,
            u64::MAX,
            0xffff_ffff_0000_0000,
            1,
            3,
            0x0000_0001_0000_0002,
        ];
        const ROUNDS: [u64; 8] = [
            0,
            1,
            2,
            u64::MAX,
            0xffff_ffff_ffff_fffe,
            0x0000_0001_0000_0000,
            0xffff_ffff_0000_0001,
            1,
        ];
        run(
            ssx3_ee::s14::f_003f33b0__generated,
            a_lobby_cipher_init,
            0x003f_33b0,
            120,
            &|c, r, seed| {
                elf_image(c);
                fill(c, r, STATE, 0x110 / 4);
                fill(c, r, KEY, 0x40 / 4);
                let key_len = KEY_LENS[((seed / 2) % 6) as usize];
                let rounds = ROUNDS[((seed / 12) % 8) as usize];
                let key_bytes: &[u8] = match (seed / 2) % 6 {
                    0 => b"",
                    1 => b"",
                    2 => b"secret",
                    _ => b"key",
                };
                put_cstr(c, KEY, key_bytes);
                let gp = c.g[GP][0] as u32;
                put32(
                    c,
                    gp.wrapping_add(LOBBY_CIPHER_INITIALIZED_GP),
                    if seed % 2 == 0 { 0 } else { 1 },
                );
                c.g[A0][0] = sx(STATE);
                c.g[A1][0] = sx(KEY);
                c.g[A2][0] = key_len;
                c.g[A3][0] = rounds;
            },
        );
    }

    // --- Lobby_CipherApply. -------------------------------------------------------------------
    // Branches: len <= 0 (0, -1, noncanonical negative), len 1..8 through the swap/keystream
    // loop, noncanonical positive len with low word 0 (one iteration before the signed
    // 32-bit decrement goes negative), cursor wrap 0xff -> 0, and the accumulator shifts.

    #[test]
    fn lobby_cipher_apply_boundary() {
        const STATE: u32 = OBJ;
        const BUF: u32 = AUX;
        const LENS: [u64; 10] = [
            0,
            u64::MAX,
            1,
            2,
            3,
            7,
            0x0000_0001_0000_0000,
            0xffff_ffff_0000_0000,
            8,
            4,
        ];
        run_leaf(
            ssx3_ee::s14::f_003f3530__generated,
            a_lobby_cipher_apply,
            0x003f_3530,
            120,
            &|c, r, seed| {
                elf_image(c);
                fill(c, r, STATE, 0x110 / 4);
                fill(c, r, BUF, 0x40 / 4);
                let cursor = [0u32, 1, 0xfe, 0xff][(seed / 10 % 4) as usize];
                c.bus.write8(STATE + LOBBY_CIPHER_CURSOR, cursor as u8);
                let len = LENS[(seed % 10) as usize];
                c.g[A0][0] = sx(STATE);
                c.g[A1][0] = sx(BUF);
                c.g[A2][0] = len;
            },
        );
    }

    // --- SocketLookup_Done. -------------------------------------------------------------------
    // Branches: status <= 0 (skips the address query; 0, -1, 0x80000000) and status > 0
    // (submits `name.addr` too). Both requests journal their full register arguments and the
    // two stack words handed to DirtyRpc_Call; the remote handle is sign-extended from the
    // object's word.

    v0_pair!(
        old_lookup_done,
        new_lookup_done,
        ssx3_ee::s14::f_003f3860__generated,
        a_socket_lookup_done
    );

    #[test]
    fn socket_lookup_done_boundary() {
        const LOOKUP: u32 = OBJ;
        const STATUSES: [u32; 6] = [0, 1, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0x1234_5678];
        run(
            old_lookup_done,
            new_lookup_done,
            0x003f_3860,
            80,
            &|c, r, seed| {
                fill(c, r, LOOKUP, 0x80 / 4);
                let status = STATUSES[(seed % 6) as usize];
                put32(c, LOOKUP + LOOKUP_STATUS, status);
                let remote = if seed % 2 == 0 {
                    r.next_u32()
                } else {
                    0x8000_0000 | (r.next_u32() & 0x7fff)
                };
                put32(c, LOOKUP + LOOKUP_REMOTE_HANDLE, remote);
                c.g[A0][0] = sx(LOOKUP);
            },
        );
    }

    // --- SocketLookup_Free. -------------------------------------------------------------------
    // No branches beyond the callee calls: `name.free` request init, DirtyRpc_Call with the
    // remote handle and two zero stack words, then Net_RpcFree with the whole lookup pointer.

    #[test]
    fn socket_lookup_free_boundary() {
        const LOOKUP: u32 = OBJ;
        run(
            ssx3_ee::s14::f_003f3940__generated,
            a_socket_lookup_free,
            0x003f_3940,
            40,
            &|c, r, seed| {
                fill(c, r, LOOKUP, 0x80 / 4);
                let remote = r.next_u32();
                put32(c, LOOKUP + LOOKUP_REMOTE_HANDLE, remote);
                let lookup = if seed % 2 == 0 {
                    LOOKUP as u64
                } else {
                    (0x0000_0002u64 << 32) | LOOKUP as u64
                };
                c.g[A0][0] = lookup;
            },
        );
    }

    // --- SocketLookup_Create. -----------------------------------------------------------------
    // Branches: allocation fails (returns 0, no further calls); allocation succeeds with a
    // canonical or noncanonical pointer (MEMSET, callback stores, `name.look` init, then
    // DirtyRpc_Call with host in T0, service in A3 and -1 in T1); returned pointer whole.

    v0_pair!(
        old_lookup_create,
        new_lookup_create,
        ssx3_ee::s14::f_003f39c8__generated,
        a_socket_lookup_create
    );

    #[test]
    fn socket_lookup_create_boundary() {
        const LOOKUP: u32 = OBJ;
        run(
            old_lookup_create,
            new_lookup_create,
            0x003f_39c8,
            60,
            &|c, r, seed| {
                fill(c, r, LOOKUP, 0x80 / 4);
                let alloc = match seed % 3 {
                    0 => 0u64,
                    1 => LOOKUP as u64,
                    _ => (0x0000_0001u64 << 32) | LOOKUP as u64,
                };
                c.bus.write64(CFG + CFG_ALLOC, alloc);
                let host = match seed % 5 {
                    0 => 0u64,
                    1 => 0xffff_ffff_ffff_ffff,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                let service = match seed % 7 {
                    0 => 0u64,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = host;
                c.g[A1][0] = service;
            },
        );
    }

    // --- SocketLookup. ------------------------------------------------------------------------
    // Forwarding wrapper: host/service forwarded whole to SocketLookup_Create, and the full
    // 64-bit answer returned unchanged (0, canonical pointer, noncanonical pointer).

    v0_pair!(
        old_socket_lookup,
        new_socket_lookup,
        ssx3_ee::s14::f_003f3a98__generated,
        a_socket_lookup
    );

    #[test]
    fn socket_lookup_boundary() {
        const LOOKUP: u32 = OBJ;
        run(
            old_socket_lookup,
            new_socket_lookup,
            0x003f_3a98,
            40,
            &|c, r, seed| {
                let result = match seed % 3 {
                    0 => 0u64,
                    1 => LOOKUP as u64,
                    _ => (0x0000_0004u64 << 32) | LOOKUP as u64,
                };
                c.bus.write64(CFG + CFG_LOOKUP, result);
                let host = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let service = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A0][0] = host;
                c.g[A1][0] = service;
            },
        );
    }

    // --- SocketLookupSync. --------------------------------------------------------------------
    // Branches: creation fails (returns 0); done callback answers nonzero immediately (0, 1
    // and 2 zero polls first, then nonzero); the done callback is re-read each poll; the free
    // callback receives the whole lookup pointer and mutates the address field, while the
    // returned address is the value read before that free call.

    v0_pair!(
        old_socket_lookup_sync,
        new_socket_lookup_sync,
        ssx3_ee::s14::f_003f3ab8__generated,
        a_socket_lookup_sync
    );

    #[test]
    fn socket_lookup_sync_boundary() {
        const LOOKUP: u32 = OBJ;
        run(
            old_socket_lookup_sync,
            new_socket_lookup_sync,
            0x003f_3ab8,
            120,
            &|c, r, seed| {
                fill(c, r, LOOKUP, 0x80 / 4);
                let made = match seed % 4 {
                    0 => 0u64,
                    1 => LOOKUP as u64,
                    2 => (0x0000_0002u64 << 32) | LOOKUP as u64,
                    _ => (0xffff_ffffu64 << 32) | LOOKUP as u64,
                };
                c.bus.write64(CFG + CFG_LOOKUP, made);
                put32(c, LOOKUP + LOOKUP_DONE_CALLBACK, LOOKUP_DONE_ADDR);
                put32(c, LOOKUP + LOOKUP_FREE_CALLBACK, LOOKUP_FREE_ADDR);
                let original = r.next_u32();
                put32(c, LOOKUP + LOOKUP_ADDRESS, original);
                put32(c, CFG + CFG_FREE_MUTATE, r.next_u32());
                let left = [0u32, 1, 2, 3][((seed / 4) % 4) as usize];
                put32(c, CFG + CFG_DONE_LEFT, left);
                let host = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let service = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A0][0] = host;
                c.g[A1][0] = service;
            },
        );
    }

    // --- Lobby_EncryptString / Lobby_DecryptString. -------------------------------------------
    // The cipher and the request-record callees run real code on the old side and are folded
    // into the typed side. Branches (encrypt): null input (the shared stream makes the text),
    // text that ends before `n` (switch to the shared stream mid-string), control/DEL/space
    // characters (the 0x7f substitution), `n` of 0, 1, 2, and a noncanonical `n` with a high
    // word; the lazy static cipher initialisation both pending and done. (decrypt): `n` of 0, 1,
    // 2 and longer, a NUL in the input, a decoded 0x7f stopping the scan, running out of `n`.
    // The old character byte of a null-input first round was uninitialised stack: the fixture
    // zeroes the old frame, where the typed side starts it at 0.

    fn lobby_string_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, decrypt: bool) {
        const IN: u32 = AUX;
        const KEY: u32 = AUX + 0x100;
        elf_image(c);
        for i in 0..0x6cu32 {
            put32(c, crate::difftest::SP - 0x1b0 + 4 * i, 0);
        }
        let gp = c.g[GP][0] as u32;
        put32(
            c,
            gp.wrapping_add(LOBBY_CIPHER_INITIALIZED_GP),
            (seed / 3 % 2) as u32,
        );
        fill(c, r, LOBBY_CIPHER_STATIC_STATE, 0x110 / 4);
        put32(c, CFG + CFG_REAL, 1);
        for i in 0..0x40u32 {
            c.bus.write8(OUT + i, 0xcd);
        }
        put_cstr(c, KEY, b"secret");
        let case = seed % 8;
        let input: Option<Vec<u8>> = if decrypt {
            let mut text: Vec<u8> = (0..24)
                .map(|_| 0x20 + (r.next_u32() % 0x60) as u8)
                .collect();
            let stop = [5usize, 24, 2, 9, 12, 20, 6, 24][case as usize];
            text.truncate(stop.min(24));
            Some(text)
        } else {
            match case {
                0 => None,
                1 => Some(b"Hello, World!".to_vec()),
                2 => Some(b"abc".to_vec()),
                3 => Some(vec![0x01, 0x7f, b'~', b' ']),
                4 | 5 => Some(b"zz".to_vec()),
                6 => Some(b"xy".to_vec()),
                _ => Some(b"abcdefgh".to_vec()),
            }
        };
        let in_ptr = match &input {
            Some(text) => {
                put_cstr(c, IN, text);
                IN
            }
            None => 0,
        };
        let n: u64 = match (decrypt, case) {
            (false, 0) => 6,
            (false, 1) => 20,
            (false, 2) => 10,
            (false, 3) => 5,
            (false, 4) => 0,
            (false, 5) => 1,
            (false, 6) => 2,
            (false, _) => 0x0000_0001_0000_0003,
            (true, 0) => 0,
            (true, 1) => 1,
            (true, 2) => 2,
            (true, 3) => 6,
            (true, 4) => 30,
            (true, 5) => 4,
            (true, 6) => 0x0000_0001_0000_0004,
            (true, _) => 12,
        };
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = n;
        c.g[A2][0] = sx(in_ptr);
        c.g[A3][0] = sx(KEY);
        c.g[T0][0] = [u64::MAX, 6, 6][(seed / 6 % 3) as usize];
        c.g[T1][0] = [1u64, 2, 0][(seed / 4 % 3) as usize];
    }

    v0_pair!(
        old_lobby_encrypt_string,
        new_lobby_encrypt_string,
        ssx3_ee::s14::f_003f35d0__generated,
        a_lobby_encrypt_string
    );

    #[test]
    fn lobby_encrypt_string_boundary() {
        run_native(
            old_lobby_encrypt_string,
            new_lobby_encrypt_string,
            0x003f_35d0,
            96,
            &|c, r, seed| lobby_string_fixture(c, r, seed, false),
        );
    }

    v0_pair!(
        old_lobby_decrypt_string,
        new_lobby_decrypt_string,
        ssx3_ee::s14::f_003f3748__generated,
        a_lobby_decrypt_string
    );

    #[test]
    fn lobby_decrypt_string_boundary() {
        run_native(
            old_lobby_decrypt_string,
            new_lobby_decrypt_string,
            0x003f_3748,
            160,
            &|c, r, seed| lobby_string_fixture(c, r, seed, true),
        );
    }

    // --- DirtyRpc request records for NetConnStartup / NetConnQuery. ----------------------------
    // The service directory is three entries ("netw"/"crea", "netw"/"list", "name"/"look") at
    // `DIRECTORY`; the old frame's request record is pre-seeded at the (equal) typed address.

    const DIRECTORY: u32 = DATA + 0x28000;

    fn rpc_directory_fixture(c: &mut Cpu, seed: u32, request: u32) {
        let entries: [[u32; 4]; 3] = [
            [0, NET_RPC_SERVICE, NET_RPC_CREATE, 0x1111],
            [1, NET_RPC_SERVICE, NET_RPC_LIST, 0x2222],
            [2, 0x6e61_6d65, 0x6c6f_6f6b, 0x3333],
        ];
        for (i, e) in entries.iter().enumerate() {
            for (j, w) in e.iter().enumerate() {
                put32(c, DIRECTORY + 16 * i as u32 + 4 * j as u32, *w);
            }
        }
        let state = DIRTY_RPC_STATE;
        put32(c, state + RPC_DIRECTORY_BEGIN, DIRECTORY);
        let count = if seed % 5 == 2 { 0 } else { 3 };
        put32(c, state + RPC_DIRECTORY_END, DIRECTORY + 16 * count);
        // The request record at `request`: untouched garbage, a cached record naming the
        // service (index 0 / 1), the same with a stale id, and an out-of-range index.
        let service_func = if seed % 2 == 0 {
            [NET_RPC_CREATE, 0u32]
        } else {
            [NET_RPC_LIST, 1u32]
        };
        match seed % 5 {
            1 => {
                put32(c, request + RPC_HANDLE_INDEX, service_func[1]);
                put32(c, request + RPC_HANDLE_MODULE, NET_RPC_SERVICE);
                put32(c, request + RPC_HANDLE_FUNC, service_func[0]);
                put32(
                    c,
                    request + RPC_HANDLE_ID,
                    [0x1111, 0x2222][service_func[1] as usize],
                );
            }
            3 => {
                put32(c, request + RPC_HANDLE_INDEX, service_func[1]);
                put32(c, request + RPC_HANDLE_MODULE, NET_RPC_SERVICE);
                put32(c, request + RPC_HANDLE_FUNC, service_func[0]);
                put32(c, request + RPC_HANDLE_ID, 0xdead);
            }
            4 => {
                put32(c, request + RPC_HANDLE_INDEX, 200);
                put32(c, request + RPC_HANDLE_MODULE, NET_RPC_SERVICE);
                put32(c, request + RPC_HANDLE_FUNC, service_func[0]);
                put32(c, request + RPC_HANDLE_ID, 0x1111);
            }
            _ => {
                for i in 0..4u32 {
                    put32(c, request + 4 * i, 0);
                }
            }
        }
    }

    // --- NetConnStartup. ----------------------------------------------------------------------
    // Branches: already open (-1, no calls; nonzero and sign-bit flags), not started (IsStarted
    // answers 0, -1: Startup and InitIop run) and started (1, positive), the request resolved
    // from the directory (found / cached / stale / out-of-range / absent); the whole 64-bit
    // parameter lane reaches IsStarted (a0) and DirtyRpc_Call (t0); the module-id pointer and
    // the blocking completion are the two outgoing stack words.

    v0_pair!(
        old_net_conn_startup,
        new_net_conn_startup,
        ssx3_ee::s14::f_003f3b18__generated,
        a_net_conn_startup
    );

    #[test]
    fn net_conn_startup_boundary() {
        run_native(
            old_net_conn_startup,
            new_net_conn_startup,
            0x003f_3b18,
            60,
            &|c, r, seed| {
                let gp = c.g[GP][0] as u32;
                let open = match seed % 6 {
                    0 | 1 | 2 => 0u32,
                    3 => 1,
                    4 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, gp + NET_CONN_OPEN_GP, open);
                put32(
                    c,
                    CFG + CFG_STARTED,
                    [0u32, 0xffff_ffff, 1, 0x7fff_ffff][(seed / 6 % 4) as usize],
                );
                rpc_directory_fixture(c, seed / 3, crate::difftest::SP - 0x50 + 0x10);
                let params = match seed % 4 {
                    0 => sx(DATA + 0x29000),
                    1 => (0x0000_0005u64 << 32) | (DATA + 0x29000) as u64,
                    2 => 0,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = params;
            },
        );
    }

    // --- NetConnQuery. ------------------------------------------------------------------------
    // Branches: the request resolved from the directory five ways (see the fixture), the reply
    // word written through the stack pointer and read back sign-extended (0, 4, -1,
    // 0x80000000), `max_configs << 8` with a wrapping count, the whole 64-bit `self` and
    // config-list lanes.

    v0_pair!(
        old_net_conn_query,
        new_net_conn_query,
        ssx3_ee::s14::f_003f3bc8__generated,
        a_net_conn_query
    );

    #[test]
    fn net_conn_query_boundary() {
        run_native(
            old_net_conn_query,
            new_net_conn_query,
            0x003f_3bc8,
            80,
            &|c, r, seed| {
                let gp = c.g[GP][0] as u32;
                put32(c, gp + NET_CONN_MODULE_GP, r.next_u32());
                put32(c, CFG + CFG_WRITE_REPLY, 1);
                put32(
                    c,
                    CFG + CFG_REPLY,
                    [0u32, 4, 0xffff_ffff, 0x8000_0000, 7][(seed / 5 % 5) as usize],
                );
                rpc_directory_fixture(c, seed, crate::difftest::SP - 0x70 + 0x10);
                let this = match seed % 3 {
                    0 => sx(DATA + 0x29000),
                    1 => (0x0000_0003u64 << 32) | (DATA + 0x29000) as u64,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = this;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A2][0] =
                    [1u64, 0x7f, 0x0100_0001, 0xffff_ffff_ffff_ffff][(seed / 3 % 4) as usize];
            },
        );
    }
}

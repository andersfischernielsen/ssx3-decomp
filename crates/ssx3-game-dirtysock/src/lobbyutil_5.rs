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
//! - `Lobby_DecryptString` (0x003f3748): the cipher context is Rust's own state, the stream byte
//!   a Rust local (the typed `cipher_init` / `cipher_apply`, no longer legacy callees). The old
//!   stream byte was a stale stack byte; it starts at 0 here.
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
use crate::tags_2::poll;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CRYPT_MD5_TRANSFORM: u32 = 0x003f_2220;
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
const MD5_SIZE: usize = (MD5_BLOCK + MD5_BLOCK_BYTES) as usize;
const MD5_DIGEST_BYTES: u32 = 16;
const MD5_HEX_TABLE_GP: u32 = 0x1aa8;
const MD5_INITIAL_STATE: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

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
const LOBBY_CIPHER_SIZE: usize = LOBBY_CIPHER_ACCUMULATOR as usize + 4;
/// A second key for the shared cipher.
const LOBBY_CIPHER_STIR_TEXT: u32 = 0x0049_7018;
const LOBBY_ENCRYPT_LETTER: u32 = 0x003f_3670;
const LOBBY_DECRYPT_LETTER: u32 = 0x003f_37c0;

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

// --- Digest and cipher states. ----------------------------------------------------------------

/// The state of a digest or a cipher, by offset: a record of the game or bytes of the caller.
pub(crate) trait State {
    fn byte(&self, c: &mut Cpu, at: u32) -> u32;
    fn set_byte(&mut self, c: &mut Cpu, at: u32, value: u32);
    fn word(&self, c: &mut Cpu, at: u32) -> u32;
    fn set_word(&mut self, c: &mut Cpu, at: u32, value: u32);
}

/// A record at this address, whose whole register the block transform gets.
pub(crate) struct Guest(pub(crate) u64);

impl Guest {
    fn field(&self, at: u32) -> u32 {
        (self.0 as u32).wrapping_add(at)
    }
}

impl State for Guest {
    fn byte(&self, c: &mut Cpu, at: u32) -> u32 {
        c.lbu(self.field(at)) as u32
    }

    fn set_byte(&mut self, c: &mut Cpu, at: u32, value: u32) {
        c.sb(self.field(at), value.into());
    }

    fn word(&self, c: &mut Cpu, at: u32) -> u32 {
        rd32(c, self.field(at))
    }

    fn set_word(&mut self, c: &mut Cpu, at: u32, value: u32) {
        c.sw(self.field(at), value.into());
    }
}

impl<const N: usize> State for [u8; N] {
    fn byte(&self, _: &mut Cpu, at: u32) -> u32 {
        self[at as usize].into()
    }

    fn set_byte(&mut self, _: &mut Cpu, at: u32, value: u32) {
        self[at as usize] = value as u8;
    }

    fn word(&self, _: &mut Cpu, at: u32) -> u32 {
        let at = at as usize;
        u32::from_le_bytes([self[at], self[at + 1], self[at + 2], self[at + 3]])
    }

    fn set_word(&mut self, _: &mut Cpu, at: u32, value: u32) {
        let at = at as usize;
        self[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// A digest state, which can take its full block in.
trait Digest: State {
    fn transform(&mut self, c: &mut Cpu) -> R<()>;
}

impl Digest for Guest {
    fn transform(&mut self, c: &mut Cpu) -> R<()> {
        call_full(c, CRYPT_MD5_TRANSFORM, [self.0, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    }
}

impl Digest for [u8; MD5_SIZE] {
    fn transform(&mut self, c: &mut Cpu) -> R<()> {
        crate::lobbyutil_4::transform(c, self);
        Ok(())
    }
}

/// An MD5 digest in progress.
pub(crate) struct Md5([u8; MD5_SIZE]);

impl Md5 {
    pub(crate) fn new(c: &mut Cpu) -> Self {
        let mut state = [0; MD5_SIZE];
        md5_init(c, &mut state);
        Self(state)
    }

    /// Take in `len` bytes at `data`, or its text if `len` is negative.
    pub(crate) fn update(&mut self, c: &mut Cpu, data: u32, len: u64) -> R<()> {
        md5_update(c, &mut self.0, data, len)
    }

    /// Write the digest to `out`, in the form that `size` asks for ([`crypt_md5_final`]).
    pub(crate) fn finish(mut self, c: &mut Cpu, out: u32, size: u64) -> R<u32> {
        md5_final(c, &mut self.0, out, size)
    }
}

// --- CryptMD5_Init. ---------------------------------------------------------------------------

/// `void CryptMD5_Init(CryptMD5Context* ctx)` (0x3f30f0): seed the four digest words and clear
/// the byte count. The old epilogue leaves the initial D word in `v0`.
pub fn crypt_md5_init(c: &mut Cpu, ctx: u32) -> u32 {
    md5_init(c, &mut Guest(ctx.into()))
}

fn md5_init(c: &mut Cpu, ctx: &mut impl State) -> u32 {
    ctx.set_word(c, MD5_STATE_A, MD5_INITIAL_STATE[0]);
    ctx.set_word(c, MD5_STATE_D, MD5_INITIAL_STATE[3]);
    ctx.set_word(c, MD5_STATE_B, MD5_INITIAL_STATE[1]);
    ctx.set_word(c, MD5_STATE_C, MD5_INITIAL_STATE[2]);
    ctx.set_word(c, MD5_COUNT, 0);
    MD5_INITIAL_STATE[3]
}

// --- CryptMD5_Update. -------------------------------------------------------------------------

/// `void CryptMD5_Update(ctx, const void* data, u64 len)` (0x3f3128): a negative `len` (whole
/// 64-bit signed) scans `data` for the NUL terminator first; then feed `len` bytes into the
/// block, calling `CryptMD5_Transform` each time the 64-byte block fills. The context address
/// is forwarded whole to the transform.
pub fn crypt_md5_update(c: &mut Cpu, ctx: u64, data: u32, len: u64) -> R<()> {
    md5_update(c, &mut Guest(ctx), data, len)
}

fn md5_update(c: &mut Cpu, ctx: &mut impl Digest, data: u32, len: u64) -> R<()> {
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
    let mut cursor: u64 = (ctx.word(c, MD5_COUNT) & (MD5_BLOCK_BYTES - 1)) as u64;
    if (count_left as i64) > 0 {
        let mut byte = c.lbu(data_ptr);
        loop {
            let at = MD5_BLOCK + cursor as u32;
            data_ptr = data_ptr.wrapping_add(1);
            cursor = sx((cursor as u32).wrapping_add(1));
            ctx.set_byte(c, at, byte as u32);
            let count = ctx.word(c, MD5_COUNT).wrapping_add(1);
            let not_full = cursor != u64::from(MD5_BLOCK_BYTES);
            ctx.set_word(c, MD5_COUNT, count);
            if !not_full {
                ctx.transform(c)?;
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
    md5_final(c, &mut Guest(ctx), out, size)
}

fn md5_final(c: &mut Cpu, ctx: &mut impl Digest, out: u32, size: u64) -> R<u32> {
    let mut out_ptr = out;
    let mut a2: u64 = (ctx.word(c, MD5_COUNT) & (MD5_BLOCK_BYTES - 1)) as u64;
    let mut pad_byte: u32 = 0x80;
    let mut at = MD5_BLOCK + a2 as u32;
    loop {
        ctx.set_byte(c, at, pad_byte);
        a2 = sx((a2 as u32).wrapping_add(1));
        let not_full = a2 != u64::from(MD5_BLOCK_BYTES);
        pad_byte = 0;
        if !not_full {
            ctx.transform(c)?;
            a2 = 0;
        }
        let keep_padding = a2 != 0x38;
        at = MD5_BLOCK + a2 as u32;
        if keep_padding {
            if event_due(c) {
                deliver_event_here(c, MD5_FINAL_PAD);
            }
        } else {
            break;
        }
    }

    let count_word = ctx.word(c, MD5_COUNT);
    let low_byte = ctx.byte(c, MD5_COUNT);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 5, 0);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 6, 0);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 7, 0);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 1, count_word >> 5);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 4, count_word >> 29);
    ctx.set_byte(c, MD5_LENGTH_FIELD, low_byte << 3);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 2, count_word >> 13);
    ctx.set_byte(c, MD5_LENGTH_FIELD + 3, count_word >> 21);
    ctx.transform(c)?;

    let as_hex = ((size as i64) < 33) as u64;
    let a3b = as_hex;
    let mut a2b: u64 = 0;
    let mut word: u32 = 0;
    loop {
        let lane = (a2b as u32) & 3;
        let word_index = ((a2b as u32) as i32 >> 2) as u32;
        if lane == 0 {
            word = ctx.word(c, MD5_STATE_A + 4 * word_index);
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
    cipher_init(c, &mut Guest(state.into()), key, key_len, rounds)
}

fn cipher_init(c: &mut Cpu, state: &mut impl State, key: u32, key_len: u64, rounds: u64) -> R<()> {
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
        loop {
            state.set_byte(c, t1 as u32, t1 as u32);
            t1 = sx((t1 as u32).wrapping_sub(1));
            let more = (t1 as i64) >= 0;
            if more {
                if event_due(c) {
                    deliver_event_here(c, LOBBY_CIPHER_INIT_FILL);
                }
            } else {
                state.set_byte(c, LOBBY_CIPHER_CURSOR, 0);
                state.set_word(c, LOBBY_CIPHER_ACCUMULATOR, 0);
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
                let slot = (old_t1 as u32) & LOBBY_CIPHER_MASK;
                a1 >>= 8;
                let a3 = state.byte(c, slot);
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
                let at = a1 & 0xff;
                let v0b = state.byte(c, at);
                state.set_byte(c, slot, v0b);
                state.set_byte(c, at, a3);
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
    let mut at = buf;
    cipher_apply(c, &mut Guest(state.into()), len, |c, key| {
        let input = c.lbu(at) as u32;
        c.sb(at, (input ^ key).into());
        at = at.wrapping_add(1);
    });
    Ok(())
}

/// Give the next `len` bytes of the cipher stream to `take`.
fn cipher_apply(
    c: &mut Cpu,
    state: &mut impl State,
    len: u64,
    mut take: impl FnMut(&mut Cpu, u32),
) {
    let mut remaining = len;
    let mut cursor = state.byte(c, LOBBY_CIPHER_CURSOR);
    let mut accumulator = state.word(c, LOBBY_CIPHER_ACCUMULATOR);
    if (remaining as i64) > 0 {
        loop {
            let old_cursor = cursor;
            let acc_low = accumulator & 0xff;
            accumulator >>= 8;
            let old_byte = state.byte(c, old_cursor);
            cursor = (old_cursor.wrapping_add(1)) & LOBBY_CIPHER_MASK;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let new_byte = state.byte(c, cursor);
            let idx = (acc_low ^ old_byte)
                .wrapping_shl(2)
                .wrapping_add(LOBBY_CIPHER_CRC_TABLE);
            accumulator ^= rd32(c, idx);
            let acc_slot = accumulator & 0xff;
            let acc_byte = state.byte(c, acc_slot);
            state.set_byte(c, cursor, acc_byte);
            let diff = (new_byte.wrapping_sub(acc_byte)) & LOBBY_CIPHER_MASK;
            state.set_byte(c, acc_slot, new_byte);
            let key_byte = state.byte(c, diff);
            take(c, key_byte);
            if (remaining as i64) > 0 {
                if event_due(c) {
                    deliver_event_here(c, LOBBY_CIPHER_APPLY_BYTE);
                }
            } else {
                break;
            }
        }
    }
    state.set_word(c, LOBBY_CIPHER_ACCUMULATOR, accumulator);
    state.set_byte(c, LOBBY_CIPHER_CURSOR, cursor);
}

// --- Lobby_EncryptString. ---------------------------------------------------------------------

/// `int Lobby_EncryptString(char* dst, int size, const char* src, const char* key, int key_len,
/// int rounds)` (0x3f35d0): encrypt the text at `src` into the `size` bytes at `dst`, as letters
/// and with a NUL, so `dst` can be `src`. Random letters of the shared cipher, which each key
/// stirs, fill the rest after the end of the text. The original started them from an unset byte
/// if there is no text at all; here that byte is 0.
pub fn lobby_encrypt_string(
    c: &mut Cpu,
    dst: u32,
    size: i32,
    src: u32,
    [key, key_len, rounds]: [u64; 3],
) -> R<()> {
    /// The letters are ' ' to '~' and, for what is not one, DEL.
    const FIRST: u32 = b' ' as u32;
    const LETTERS: u32 = 0x60;
    const OTHER: u32 = 0x7f;
    const SHIFT: u32 = 0x40;
    const FRAME: u32 = 0x1b0;
    with_stack(c, FRAME, |c, _| {
        let mut own = [0; LOBBY_CIPHER_SIZE];
        let mut shared = Guest(LOBBY_CIPHER_STATIC_STATE.into());
        let key = key as u32;
        cipher_init(c, &mut own, key, key_len, rounds)?;
        let stir = sx(0u32.wrapping_sub(rounds as u32));
        cipher_init(c, &mut shared, key, key_len, stir)?;
        cipher_init(c, &mut shared, LOBBY_CIPHER_STIR_TEXT, u64::MAX, u64::MAX)?;
        let [mut src, mut dst] = [src, dst];
        let mut left = size;
        let [mut letter, mut stream] = [0; 2];
        while left > 1 {
            if src != 0 {
                letter = c.lbu(src) as u32;
                src = if letter == 0 { 0 } else { src.wrapping_add(1) };
            } else {
                cipher_apply(c, &mut shared, 1, |_, key| letter ^= key);
                letter = (letter & 0x3f) + FIRST;
            }
            if !(FIRST..OTHER).contains(&letter) {
                letter = OTHER;
            }
            left -= 1;
            cipher_apply(c, &mut own, 1, |_, key| stream ^= key);
            let shift = stream % LETTERS + SHIFT;
            c.sb(dst, ((letter + shift) % LETTERS + FIRST).into());
            dst = dst.wrapping_add(1);
            if left > 1 {
                poll(c, LOBBY_ENCRYPT_LETTER);
            }
        }
        if left > 0 {
            c.sb(dst, 0);
        }
        Ok(())
    })
}

// --- Lobby_DecryptString. ---------------------------------------------------------------------

/// `int Lobby_DecryptString(char* dst, i64 size, const char* src, const char* key, i64 key_len,
/// i64 rounds)` (0x3f3748): the inverse of [`lobby_encrypt_string`]: decode `src` into at most
/// `size - 1` letters, stopping at the NUL of `src` or at a decoded DEL, then a NUL when the scan
/// stopped short of `size` (compared as the whole 64-bit lane). The cipher is Rust's own state,
/// stirred by the key alone (not the shared one).
pub fn lobby_decrypt_string(
    c: &mut Cpu,
    dst: u32,
    size: u64,
    src: u32,
    [key, key_len, rounds]: [u64; 3],
) -> R<()> {
    const FIRST: u32 = b' ' as u32;
    const LETTERS: u32 = 0x60;
    const OTHER: i32 = 0x7f;
    const SHIFT: u32 = 0x40;
    const FRAME: u32 = 0x1b0;
    with_stack(c, FRAME, |c, _| {
        let mut own = [0; LOBBY_CIPHER_SIZE];
        cipher_init(c, &mut own, key as u32, key_len, rounds)?;
        let limit = sx((size as u32).wrapping_sub(1)) as i64;
        let mut dst = dst;
        // How many letters of `src` were taken.
        let mut taken: i64 = 0;
        // The old frame's stream byte starts at 0 (a stale stack byte in the original).
        let mut stream = 0u32;
        if limit > 0 {
            let mut letter = c.lbu(src) as u32;
            taken = 1;
            while letter != 0 {
                cipher_apply(c, &mut own, 1, |_, key| stream ^= key);
                let shift = (stream % LETTERS).wrapping_sub(SHIFT);
                let plain = ((letter.wrapping_sub(shift) as i32) % LETTERS as i32) as u32;
                let plain = plain.wrapping_add(FIRST);
                c.sb(dst, plain.into());
                if plain as u8 as i8 as i32 == OTHER {
                    break;
                }
                dst = dst.wrapping_add(1);
                if taken >= limit {
                    break;
                }
                letter = c.lbu(src.wrapping_add(taken as u32)) as u32;
                taken += 1;
                if letter == 0 {
                    break;
                }
                poll(c, LOBBY_DECRYPT_LETTER);
            }
        }
        if taken < size as i64 {
            c.sb(dst, 0);
        }
        Ok(())
    })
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

fn a_lobby_encrypt_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg(c, 1) as i32;
    let cipher = [arg64(c, 3), arg64(c, 4), arg64(c, 5)];
    if lobby_encrypt_string(c, arg(c, 0), size, arg(c, 2), cipher).is_ok() {
        set_ret(c, 0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_decrypt_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let cipher = [arg64(c, 3), arg64(c, 4), arg64(c, 5)];
    if lobby_decrypt_string(c, arg(c, 0), arg64(c, 1), arg(c, 2), cipher).is_ok() {
        set_ret(c, 0);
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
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
}

#[cfg(all(test, feature = "ee-reference"))]
mod encrypt_tests {
    use super::*;
    use crate::difftest::{Rng, GAME_GP};
    use crate::net_fakes::*;
    use crate::ssx3_ee::s14;

    const DEST: u32 = OBJECT;
    const KEY: &[u8] = b"Kaori & Zoe";

    fn encrypt(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        const TEXTS: [&[u8]; 6] = [
            b"Mountain Pass 7",
            b"",
            b" ~\x7f\x80\xff\x1f\t\n!",
            b"0123456789012345678901234567890123456789",
            b"a",
            b"zz",
        ];
        const SIZES: [u64; 8] = [0x21, 0x10, 2, 1, 0, u64::MAX, 3, 0x40];
        let source = text(c, 0, TEXTS[(seed % 6) as usize]);
        // In place, or no text at all.
        let source = if seed / 6 == 6 { 0 } else { pointer(r, source) };
        let dest = if seed / 6 == 5 {
            source
        } else {
            pointer(r, DEST)
        };
        let key = text(c, 1, KEY);
        // The key as text or by its length, without one, and some rounds.
        let length = [u64::MAX, KEY.len() as u64, 0, 3][(seed / 3 % 4) as usize];
        let rounds = [2, 0, 1, u64::MAX, 3][(seed % 5) as usize];
        if source == 0 || rounds == u64::MAX {
            // The original starts from what the stack held.
            clear_stack(c);
        }
        let size = SIZES[(seed % 8) as usize];
        args(c, &[dest, size, source, pointer(r, key), length, rounds]);
        // The shared cipher is there already, with some state, or not.
        let ready = u32::from(seed % 4 != 0);
        c.bus.write32(GAME_GP + LOBBY_CIPHER_INITIALIZED_GP, ready);
        if ready != 0 {
            crate::difftest::fill(
                c,
                r,
                LOBBY_CIPHER_STATIC_STATE,
                LOBBY_CIPHER_SIZE as u32 / 4,
            );
        }
    }

    const ENCRYPT: Row = Row {
        entry: 0x003f_35d0,
        old: s14::f_003f35d0__generated,
        table: TYPED,
        seeds: 48,
        fixture: encrypt,
        exits: &[(&[], Some(0))],
    };

    #[test]
    fn lobby_encrypt_string_boundary() {
        check(ENCRYPT);
    }

    /// Branches: `size` of 0, 1, 2, longer, and with a high word; a NUL in the text; a decoded
    /// DEL; the text outlasting `size`; the cipher keyed by length, by text, and by none.
    fn decrypt(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        const SIZES: [u64; 8] = [0, 1, 2, 6, 30, 4, 0x1_0000_0004, 12];
        const STOPS: [usize; 8] = [5, 24, 2, 9, 12, 20, 6, 24];
        let mut letters: Vec<u8> = (0..24)
            .map(|_| 0x20 + (r.next_u32() % 0x60) as u8)
            .collect();
        letters.truncate(STOPS[(seed % 8) as usize]);
        let source = text(c, 0, &letters);
        let key = text(c, 1, KEY);
        let length = [u64::MAX, KEY.len() as u64, 0][(seed / 6 % 3) as usize];
        let rounds = [1, 2, 0][(seed / 4 % 3) as usize];
        // The original starts its stream byte from what the stack held.
        clear_stack(c);
        let dest = pointer(r, DEST);
        let source = pointer(r, source);
        let key = pointer(r, key);
        let size = SIZES[(seed % 8) as usize];
        args(c, &[dest, size, source, key, length, rounds]);
    }

    const DECRYPT: Row = Row {
        entry: 0x003f_3748,
        old: s14::f_003f3748__generated,
        table: TYPED,
        seeds: 96,
        fixture: decrypt,
        exits: &[(&[], Some(0))],
    };

    #[test]
    fn lobby_decrypt_string_boundary() {
        check(DECRYPT);
    }

    /// Texts that another implementation made of a text and of none.
    #[test]
    fn lobby_encrypt_string_known_text() {
        fn known(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            encrypt(c, r, s, 0);
            let source = text(c, 0, b"Mountain Pass 7");
            let key = text(c, 1, KEY);
            let (source, size) = if seed == 0 { (source, 0x21) } else { (0, 12) };
            args(c, &[sx(DEST), size, sx(source), sx(key), u64::MAX, 2]);
            dirty_stack(c);
        }
        let texts: [&[u8]; 2] = [
            b"~xst['9}?z\x22KKTKysW\x22IQ#U$'p]jW:?-\0",
            b"i=F3'ejOv]v\0",
        ];
        for (seed, text) in (0..).zip(texts) {
            let (_, mut c) = alone(
                Row {
                    fixture: known,
                    ..ENCRYPT
                },
                seed,
            );
            let found: Vec<u8> = (DEST..)
                .take(text.len())
                .map(|at| c.bus.read8(at))
                .collect();
            assert_eq!(found, text);
        }
    }

    /// The two states of a digest and of a cipher, in the game's memory and in Rust's.
    #[test]
    fn owned_states_match_pointer() {
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        c.g[GP][0] = GAME_GP.into();
        c.next_event = u64::MAX;
        let c = &mut c;
        const STATE: u32 = OBJECT;
        const TEXT: u32 = OTHER;
        for length in [0, 1, 0x37, 0x38, 0x3f, 0x40, 0x41, 0x90] {
            put_text(c, TEXT, &letters(length));
            for size in [0x10, 0x21] {
                let [owned, guest] = [DEST + 0x400, DEST + 0x500];
                for at in owned..guest + 0x100 {
                    c.bus.write8(at, 0xa5);
                }
                let mut digest = Md5::new(c);
                let mut state = Guest(STATE.into());
                md5_init(c, &mut state);
                for part in [u64::MAX, length as u64] {
                    digest.update(c, TEXT, part).ok().unwrap();
                    md5_update(c, &mut state, TEXT, part).ok().unwrap();
                }
                digest.finish(c, owned, size).ok().unwrap();
                md5_final(c, &mut state, guest, size).ok().unwrap();
                for at in 0..0x100 {
                    let [owned, guest] = [owned, guest].map(|base| c.bus.read8(base + at));
                    assert_eq!(owned, guest, "{length} letters, size {size}, byte {at}");
                }
            }
        }
        let key = text(c, 0, KEY);
        let mut owned = [0xa5; LOBBY_CIPHER_SIZE];
        let mut guest = Guest(STATE.into());
        (0..LOBBY_CIPHER_SIZE as u32).for_each(|at| c.bus.write8(STATE + at, 0xa5));
        // The second call goes on with the state of the first.
        for rounds in [2, u64::MAX] {
            cipher_init(c, &mut owned, key, u64::MAX, rounds)
                .ok()
                .unwrap();
            cipher_init(c, &mut guest, key, u64::MAX, rounds)
                .ok()
                .unwrap();
            let [mut from_owned, mut from_guest] = [vec![], vec![]];
            cipher_apply(c, &mut owned, 300, |_, key| from_owned.push(key));
            cipher_apply(c, &mut guest, 300, |_, key| from_guest.push(key));
            assert_eq!(from_owned, from_guest);
            for at in 0..LOBBY_CIPHER_SIZE as u32 {
                assert_eq!(owned[at as usize], c.bus.read8(STATE + at), "byte {at}");
            }
        }
    }
}

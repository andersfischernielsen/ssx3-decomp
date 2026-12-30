//! `buddyapi_4` (dirtysock), native: the buddy client's update (`BuddyApi_Process`), the requests to
//! the I/O processor (`DirtyRpc_Call`, `DirtyRpc_InitRequest`) and what senders of these share.
//!
//! The buddy client, its roster and the text of a packet stay in guest RAM. The event that the
//! update gives to its callbacks is in guest memory lent for the update (`scratch::lend`, the old
//! frame's addresses), and the update reads it again after each. `DirtyRpc_Call` lends its
//! callee's three stack words. A `Request` to the I/O processor is Rust values until it is sent:
//! the send lends `DirtyRpc_Call` its two stack words, the record and the answer word.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! and stale argument registers left for callees that ignore them. Kernel services: none (the
//! DirtyRpc wrappers' callees are guest functions).

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::lobbyapi_6::read_record;
use crate::tags::{tag_field_find, tag_field_strnzcpy, write_text};
use crate::tags_2::poll;
use crate::tags_3::{string_value, tag_field_get_number, tag_field_get_string};
use crate::tagsunk_2::{call_through, call_wide};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const DIRTY_RPC_SEND: u32 = 0x003f_4528;
const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_ARIES_NOP: u32 = 0x003f_5908;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_PEEK: u32 = 0x003f_5a70;
const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
const BUDDY_API_DEBUG_PRINTF: u32 = 0x003e_fed0;
const BUDDY_API_DEBUG_PACKET: u32 = 0x003e_ff40;
const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_SET_STATE: u32 = 0x003f_0610;
const BUDDY_API_SEND_PRESENCE: u32 = 0x003f_0568;
const BUDDY_API_DISPATCH_MESSAGE: u32 = 0x003f_0198;
const BUDDY_API_DISCONNECT: u32 = 0x003f_0b50;
const BUDDY_API_PARSE_PRESENCE: u32 = 0x003f_02d0;
const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const LOBBY_LIST_SORT: u32 = 0x003e_e620;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The DirtyRpc transport state block and the client-table fields `DirtyRpc_InitRequest` reads.
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const DIRTY_RPC_CLIENTS: u32 = 0x4d88;
const DIRTY_RPC_CLIENTS_END: u32 = 0x4d8c;

/// A request header (`Request`): the cached entry index, the server/module tag, the key/func tag
/// and the bound IOP id word.
const REQ_INDEX: u32 = 0x0;
const REQ_SERVER: u32 = 0x4;
const REQ_KEY: u32 = 0x8;
const REQ_ID: u32 = 0xc;

/// A client-table entry (16 bytes): entry index, module tag, function tag, IOP id.
const CLIENT_SIZE: u32 = 0x10;
const CLIENT_INDEX: u32 = 0x0;
const CLIENT_SERVER: u32 = 0x4;
const CLIENT_KEY: u32 = 0x8;
const CLIENT_ID: u32 = 0xc;
const DIRTY_RPC_MAX_CLIENTS: i64 = 129;

/// The buddy client.
const BUDDY_LOOKUP: u32 = 0x00;
const BUDDY_ARIES: u32 = 0x04;
const BUDDY_STATE: u32 = 0x08;
const BUDDY_LOGIN_DEADLINE: u32 = 0x0c;
const BUDDY_PORT: u32 = 0x10;
/// Whether the roster takes names with a dot, which are not players.
const BUDDY_ACCEPT_DOTTED: u32 = 0x18;
const BUDDY_PRESENCE_DUE: u32 = 0x2c0;
const BUDDY_LOGIN: u32 = 0x394;
const BUDDY_ROSTER_HASH: u32 = 0x4a4;
const BUDDY_ROSTER_LIST: u32 = 0x4a8;
/// The callbacks, each behind its argument.
const BUDDY_MESSAGE_FN: u32 = 0x4b0;
const BUDDY_ROSTER_FN: u32 = 0x4b8;
/// How many entries of the block list are still to come.
const BUDDY_ROSTER_LEFT: u32 = 0x4bc;
const BUDDY_STATE_FN: u32 = 0x4c4;
/// The requests under way: to add a player, to remove one and to send a message.
const BUDDY_OPS: u32 = 0x4c8;
const BUDDY_OP_SIZE: u32 = 0x14;
const BUDDY_OP_COUNT: u32 = 3;
const OP_ID: u32 = 0x4;
const OP_DEADLINE: u32 = 0x8;
const OP_FN: u32 = 0x10;
const OP_ADD: u32 = BUDDY_OPS;
const OP_REMOVE: u32 = BUDDY_OPS + BUDDY_OP_SIZE;
const OP_SEND: u32 = BUDDY_OPS + 2 * BUDDY_OP_SIZE;
const BUDDY_DEBUG_FN: u32 = 0x508;

/// The states of the buddy client that its update sets or tests.
const STATE_NO_SERVER: u64 = 2;
const STATE_TIMED_OUT: u64 = 3;
const STATE_ONLINE: u64 = 5;
const STATE_LOST: u64 = 6;

/// A roster entry. Its name is at its start.
const ENTRY_SIZE: u32 = 0xb8;
const ENTRY_NAME_SIZE: u32 = 0x20;
const ENTRY_GROUP: u32 = 0x20;
const ENTRY_PRODUCT: u32 = 0x40;
const ENTRY_PRODUCT_NAME: u32 = 0x54;
const ENTRY_LANGUAGE: u32 = 0xa4;
const ENTRY_SHOW: u32 = 0xa7;
const ENTRY_FLAGS: u32 = 0xa8;
/// The id of the request that adds this player.
const ENTRY_OP_ID: u32 = 0xac;
const IS_BUDDY: u64 = 0x4;
const IS_BLOCKED: u64 = 0x200;
const IS_ADDING: u64 = 0x1_0000;
const IS_TEMPORARY: u64 = 0x10_0000;

const KEY_ID: u32 = 0x004a_4b58;
const KEY_USER: u32 = 0x004a_4ae0;
const KEY_GROUP: u32 = 0x004a_4b68;
const KEY_SIZE: u32 = 0x004a_4b88;
const KEY_FUSR: u32 = 0x004a_4b90;
const NO_TEXT: u32 = 0x004a_4ae8; // ""
const DEBUG_RECV_PREFIX: u32 = 0x004a_4b80;
const CONNECTING_FORMAT: u32 = 0x0049_6ba0;
const PRESENCE_FORMAT: u32 = 0x0049_6bb8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `f` with all eight register arguments whole (`a0`..`a3`, `t0`..`t3`); returns whole `v0`.
fn gcall_whole8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = a[i];
    }
    for i in 0..4 {
        c.g[T0 + i][0] = a[4 + i];
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- DirtyRpc_Call (0x003f4c68). ----------------------------------------------------------------

/// `int DirtyRpc_Call(a0..t3; stack +0, +8)` (0x3f4c68): `DirtyRpc_Send` with the same eight
/// register arguments, the caller's stack words `+0` and `+8` as its first two stack words and
/// `a3` again as its third; returns the callee's whole `v0`.
pub fn dirty_rpc_call(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let old_sp = c.g[SP][0] as u32;
    let word0 = c.lw(old_sp);
    let word8 = c.lw(old_sp.wrapping_add(8));
    // `DirtyRpc_Send`'s three stack words, at its `sp`: lent for the call.
    lend(c, 0x20, |c, frame| {
        c.sw(frame, word0);
        c.sw(frame.wrapping_add(8), word8);
        c.sw(frame.wrapping_add(0x10), a3);
        gcall_whole8(c, DIRTY_RPC_SEND, [a0, a1, a2, a3, t0, t1, t2, t3])
    })
}

// --- DirtyRpc_InitRequest (0x003f4c98). --------------------------------------------------------

/// `int DirtyRpc_InitRequest(Request* req, int moduleTag, int funcTag)` (0x3f4c98): return 0 when
/// the cached entry (index below 129) still holds the cached id and module tag; otherwise store
/// the tags and scan the client table, returning 1 with the entry's index and id copied on a
/// match, or -1 with both cleared when there is none.
pub fn dirty_rpc_init_request(c: &mut Cpu, req: u64, module_tag: u64, func_tag: u64) -> R<u64> {
    let r = req as u32;
    let base = DIRTY_RPC_STATE;
    let cached_server = c.lw(r.wrapping_add(REQ_SERVER));
    let same_id = module_tag == cached_server;
    let idx = c.lw(r.wrapping_add(REQ_INDEX));
    'scan: {
        'stale: {
            if !same_id {
                break 'stale;
            }
            let cached_key = c.lw(r.wrapping_add(REQ_KEY));
            if func_tag != cached_key {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            let negative = (idx as i64) < 0;
            let too_big = !((idx as i64) < DIRTY_RPC_MAX_CLIENTS);
            let idx_shift = sx((idx as u32).wrapping_mul(CLIENT_SIZE));
            if negative {
                break 'stale;
            }
            if too_big {
                break 'stale;
            }
            let beg = c.lw(base.wrapping_add(DIRTY_RPC_CLIENTS));
            let handle_id = c.lw(r.wrapping_add(REQ_ID));
            let entry = sx((idx_shift as u32).wrapping_add(beg as u32));
            let entry_id = c.lw((entry as u32).wrapping_add(CLIENT_ID));
            if entry_id != handle_id {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            let entry_server = c.lw((entry as u32).wrapping_add(CLIENT_SERVER));
            if entry_server != module_tag {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            return Ok(0);
        }
        c.sw(r.wrapping_add(REQ_KEY), func_tag);
    }
    c.sw(r.wrapping_add(REQ_SERVER), module_tag);
    let key = c.lw(r.wrapping_add(REQ_KEY));
    let found = find_client(c, module_tag, key);
    let (index, id) = found.unwrap_or_default();
    c.sw(r, index);
    c.sw(r.wrapping_add(REQ_ID), id);
    Ok(if found.is_some() { 1 } else { u64::MAX })
}

/// The index and the id of the first client of this module and function.
fn find_client(c: &mut Cpu, module: u64, function: u64) -> Option<(u64, u64)> {
    let end = c.lw(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS_END));
    let mut at = c.lw(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS));
    while at != end {
        let entry = at as u32;
        if c.lw(entry.wrapping_add(CLIENT_SERVER)) == module
            && c.lw(entry.wrapping_add(CLIENT_KEY)) == function
        {
            let index = c.lw(entry.wrapping_add(CLIENT_INDEX));
            return Some((index, c.lw(entry.wrapping_add(CLIENT_ID))));
        }
        at = sx(entry.wrapping_add(CLIENT_SIZE));
    }
    None
}

// --- Requests that wait for their answer. ------------------------------------------------------

/// A request to a module on the I/O processor: the client of its module and function, found when
/// it is made. The sender waits until it completes. Sending lends `DirtyRpc_Call` its two stack
/// words (the wait flag and where the answer goes) with the request record after them, and for
/// [`Request::ask`] the answer word after the record.
pub(crate) struct Request {
    module: u64,
    function: u64,
    index: u64,
    id: u64,
}

impl Request {
    /// The lent memory: the two stack words at `+0` and `+8`, the record, then the answer.
    const RECORD: u32 = 0x10;
    const ANSWER: u32 = 0x20;
    const SEND_BYTES: u32 = 0x20;
    const ASK_BYTES: u32 = 0x30;

    pub(crate) fn new(c: &mut Cpu, module: &[u8; 4], function: &[u8; 4]) -> Self {
        let [module, function] = [module, function].map(|tag| sx(u32::from_be_bytes(*tag)));
        let (index, id) = find_client(c, module, function).unwrap_or_default();
        Self {
            module,
            function,
            index,
            id,
        }
    }

    /// Send it with `args` in `a1`..`t3`. The answer goes to the word at `answer`, unless that
    /// is 0. Returns what the send returns.
    pub(crate) fn send(&self, c: &mut Cpu, answer: u32, args: [u64; 7]) -> R<u64> {
        lend(c, Self::SEND_BYTES, |c, at| {
            self.send_from(c, at, answer, args)
        })
    }

    /// Send it and return its answer, which it writes to a word lent for it.
    pub(crate) fn ask(&self, c: &mut Cpu, args: [u64; 7]) -> R<u64> {
        lend(c, Self::ASK_BYTES, |c, at| {
            let to = at.wrapping_add(Self::ANSWER);
            let answer = answer_at(c, to, |c| self.send_from(c, at, to, args))?;
            Ok(sx(u32::from_le_bytes(answer)))
        })
    }

    /// The send from the memory lent at `at` (the callee's `sp`).
    fn send_from(&self, c: &mut Cpu, at: u32, answer: u32, args: [u64; 7]) -> R<u64> {
        const WAIT: u64 = 1;
        let record = at.wrapping_add(Self::RECORD);
        c.sw(record.wrapping_add(REQ_INDEX), self.index);
        c.sw(record.wrapping_add(REQ_SERVER), self.module);
        c.sw(record.wrapping_add(REQ_KEY), self.function);
        c.sw(record.wrapping_add(REQ_ID), self.id);
        c.sw(at, WAIT);
        c.sw(at.wrapping_add(8), sx(answer));
        let [a1, a2, a3, t0, t1, t2, t3] = args;
        call_wide(c, DIRTY_RPC_CALL, [sx(record), a1, a2, a3, t0, t1, t2, t3])
    }
}

/// What `request` writes to `at`, or zeros: a request that cannot be sent writes nothing.
pub(crate) fn answer_at<const N: usize>(
    c: &mut Cpu,
    at: u32,
    request: impl FnOnce(&mut Cpu) -> R<u64>,
) -> R<[u8; N]> {
    let bytes = at..at.wrapping_add(N as u32);
    bytes.clone().for_each(|at| c.sb(at, 0));
    request(c)?;
    let mut answer = [0; N];
    for (byte, at) in answer.iter_mut().zip(bytes) {
        *byte = c.lbu(at) as u8;
    }
    Ok(answer)
}

// --- BuddyApi_Process (0x003f17d8). -------------------------------------------------------------

/// `void BuddyApi_Process(BuddyApi* self)` (0x3f17d8): connect once the server's address is known,
/// end what took too long, handle the server's packets and tell the game when the roster has a new
/// order. The return value is what the original leaves in `v0`.
pub fn buddy_api_process(c: &mut Cpu, this: u64) -> R<u64> {
    /// The old frame and the places of the event, the packet text slot and the name buffer in it.
    /// The callbacks and the Aries and hash calls get their addresses (the old frame's, so lent
    /// whole for the update).
    const FRAME: u32 = 0x1a0;
    const LENT_EVENT: u32 = 0x20;
    const LENT_TEXT: u32 = 0xf0;
    const PACKET_HEAD: u32 = 0x003f_1a10;
    lend(c, FRAME, |c, sp| -> R<u64> {
        let buddies = Buddies {
            api: this,
            sp,
            event: sp + LENT_EVENT,
        };
        let connection = buddies.word(c, BUDDY_ARIES);
        let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
        let connection = buddies.word(c, BUDDY_ARIES);
        call_wide(c, PROTO_ARIES_NOP, [connection])?;
        buddies.set_event(c, [0; 4]);
        buddies.connect(c)?;
        let deadline = buddies.word(c, BUDDY_LOGIN_DEADLINE);
        if deadline != 0 && deadline < now {
            buddies.set_state(c, STATE_TIMED_OUT)?;
            c.sw(buddies.at(BUDDY_STATE_FN), 0);
        }
        buddies.check_requests(c, now)?;

        let [kind_at, code_at] = [4, 8].map(|offset| sx(buddies.event + offset));
        let text_at = sp + LENT_TEXT;
        loop {
            let connection = buddies.word(c, BUDDY_ARIES);
            let args = [connection, kind_at, code_at, sx(text_at)];
            if (call_wide(c, PROTO_ARIES_PEEK, args)? as i64) < 0 {
                break;
            }
            poll(c, PACKET_HEAD);
            let text = c.lw(text_at);
            c.sw(buddies.event + 0xc, text);
            buddies.packet(c)?;
            let connection = buddies.word(c, BUDDY_ARIES);
            call_wide(c, PROTO_ARIES_RECV, [connection, 0, 0, 0, 0])?;
        }

        if buddies.word(c, BUDDY_ROSTER_FN) == 0 {
            return Ok(0);
        }
        let list = buddies.word(c, BUDDY_ROSTER_LIST);
        if call_wide(c, LOBBY_LIST_SORT, [list])? as i64 <= 0 {
            return Ok(0x726f_0000);
        }
        let list = buddies.word(c, BUDDY_ROSTER_LIST) as u32;
        buddies.set_event(c, [tag(b"rost"), 0, 0, list]);
        let [callback, arg] = [0, 4].map(|n| buddies.word(c, BUDDY_ROSTER_FN - n));
        call_through(c, callback, [this, sx(buddies.event), arg])
    })
}

/// Four letters as the word that packets, states and events carry.
pub(crate) const fn tag(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

/// The number of `key`, or 0.
fn number(c: &mut Cpu, text: u32, key: u32) -> u64 {
    let field = tag_field_find(c, text, key);
    tag_field_get_number(c, field, 0)
}

/// The name of `key` in `text`, without its domain and resource.
fn user_name(c: &mut Cpu, text: u32, key: u32) -> Vec<u8> {
    let field = tag_field_find(c, text, key);
    let name = string_value(c, field, ENTRY_NAME_SIZE.into(), NO_TEXT);
    let mut parts = name.text().split(|byte| matches!(byte, b'@' | b'/'));
    parts.next().unwrap_or_default().to_vec()
}

/// A buddy client during an update: the object, the update's frame, and the event in it that the
/// callbacks get. An event is a type, a packet's kind and code, and a pointer.
#[derive(Clone, Copy)]
struct Buddies {
    api: u64,
    sp: u32,
    event: u32,
}

impl Buddies {
    fn at(self, offset: u32) -> u32 {
        (self.api as u32).wrapping_add(offset)
    }

    fn word(self, c: &mut Cpu, offset: u32) -> u64 {
        c.lw(self.at(offset))
    }

    fn set_event(self, c: &mut Cpu, event: [u32; 4]) {
        for (word, at) in event.into_iter().zip((self.event..).step_by(4)) {
            c.sw(at, sx(word));
        }
    }

    fn is(self, c: &mut Cpu, kind: &[u8; 4]) -> bool {
        c.lw(self.event + 4) as u32 == tag(kind)
    }

    fn code(self, c: &mut Cpu) -> u64 {
        c.lw(self.event + 8)
    }

    fn text(self, c: &mut Cpu) -> u32 {
        c.lw(self.event + 0xc) as u32
    }

    fn set_state(self, c: &mut Cpu, state: u64) -> R<()> {
        call_wide(c, BUDDY_API_SET_STATE, [self.api, state])?;
        Ok(())
    }

    /// Give the event to the callback at `field`, whose argument is before it.
    fn notify(self, c: &mut Cpu, field: u32) -> R<()> {
        let [callback, arg] = [field, field - 4].map(|field| self.word(c, field));
        c.g[V0][0] = c.lw(self.event);
        call_wide(c, callback as u32, [self.api, sx(self.event), arg])?;
        Ok(())
    }

    /// Give the event, as one of this type, to the callback at `field` if there is one.
    fn notify_as(self, c: &mut Cpu, field: u32, kind: &[u8; 4]) -> R<bool> {
        let set = self.word(c, field) != 0;
        if set {
            c.sw(self.event, sx(tag(kind)));
            self.notify(c, field)?;
        }
        Ok(set)
    }

    /// Log in once the lookup of the server's address is done.
    fn connect(self, c: &mut Cpu) -> R<()> {
        /// The lookup: the address, and the functions that ask whether it is done and free it.
        const LOOKUP_ADDRESS: u32 = 0x4;
        const LOOKUP_DONE: u32 = 0x8;
        const LOOKUP_FREE: u32 = 0xc;
        let field = |c: &mut Cpu, offset: u32| {
            let lookup = self.word(c, BUDDY_LOOKUP);
            (lookup, c.lw((lookup as u32).wrapping_add(offset)))
        };
        if self.word(c, BUDDY_STATE_FN) == 0 || self.word(c, BUDDY_LOOKUP) == 0 {
            return Ok(());
        }
        let (lookup, done) = field(c, LOOKUP_DONE);
        let done = call_through(c, done, [lookup])? as i64;
        if done == 0 {
            return Ok(());
        }
        if done > 0 {
            let connection = self.word(c, BUDDY_ARIES);
            let (_, address) = field(c, LOOKUP_ADDRESS);
            let port = self.word(c, BUDDY_PORT);
            call_wide(c, PROTO_ARIES_CONNECT, [connection, address, port])?;
            let (_, address) = field(c, LOOKUP_ADDRESS);
            let port = self.word(c, BUDDY_PORT);
            let args = [self.api, sx(CONNECTING_FORMAT), address, port];
            call_wide(c, BUDDY_API_DEBUG_PRINTF, args)?;
            let login = sx(self.at(BUDDY_LOGIN));
            let args = [self.api, sx(tag(b"AUTH")), login];
            call_wide(c, BUDDY_API_SEND_PACKET, args)?;
        } else {
            self.set_state(c, STATE_NO_SERVER)?;
            c.sw(self.at(BUDDY_STATE_FN), 0);
        }
        let (lookup, free) = field(c, LOOKUP_FREE);
        call_through(c, free, [lookup])?;
        c.sw(self.at(BUDDY_LOOKUP), 0);
        Ok(())
    }

    /// Send our presence when it is due. End the connection when a request took too long, and with
    /// it every request.
    fn check_requests(self, c: &mut Cpu, now: u64) -> R<()> {
        const REQUEST_HEAD: u32 = 0x003f_1958;
        const LATER_HEAD: u32 = 0x003f_195c;
        const CANCEL_HEAD: u32 = 0x003f_19d0;
        const CANCELLED: u64 = -4i64 as u64;
        let ops = || (0..BUDDY_OP_COUNT).map(|n| BUDDY_OPS + n * BUDDY_OP_SIZE);
        if self.word(c, BUDDY_STATE) == STATE_ONLINE {
            let due = self.word(c, BUDDY_PRESENCE_DUE);
            if due != 0 && now >= due {
                call_wide(c, BUDDY_API_SEND_PRESENCE, [self.api])?;
            }
        }
        if self.word(c, BUDDY_STATE) == STATE_ONLINE {
            for op in ops() {
                let deadline = match self.word(c, op + OP_FN) {
                    0 => 0,
                    _ => self.word(c, op + OP_DEADLINE),
                };
                if deadline != 0 && deadline < now {
                    let connection = self.word(c, BUDDY_ARIES);
                    call_wide(c, PROTO_ARIES_UNCONNECT, [connection])?;
                    self.set_state(c, STATE_LOST)?;
                    break;
                }
                poll(
                    c,
                    if deadline == 0 {
                        REQUEST_HEAD
                    } else {
                        LATER_HEAD
                    },
                );
            }
        }
        if [STATE_LOST, STATE_TIMED_OUT].contains(&self.word(c, BUDDY_STATE)) {
            for op in ops() {
                if op != BUDDY_OPS {
                    poll(c, CANCEL_HEAD);
                }
                if self.word(c, op + OP_FN) != 0 {
                    let kind = self.word(c, op);
                    c.sw(self.event, kind);
                    c.sw(self.event + 8, CANCELLED);
                    self.notify(c, op + OP_FN)?;
                    c.sw(self.at(op + OP_FN), 0);
                }
            }
        }
        Ok(())
    }

    /// Handle the packet in the event. A callback can change its kind and code.
    fn packet(self, c: &mut Cpu) -> R<()> {
        /// The kind and the code of a connection that stands, and the code of one that broke.
        const CONNECTED: u64 = u64::MAX;
        const BROKEN: u64 = 0xfefe_fefe_u32 as i32 as u64;
        if self.word(c, BUDDY_DEBUG_FN) != 0 {
            let args = [self.api, sx(DEBUG_RECV_PREFIX), sx(self.event)];
            call_wide(c, BUDDY_API_DEBUG_PACKET, args)?;
        }
        if c.lw(self.event + 4) == CONNECTED {
            match self.code(c) {
                CONNECTED => self.set_state(c, STATE_ONLINE)?,
                BROKEN => self.set_state(c, STATE_LOST)?,
                _ => {}
            }
        }
        if self.is(c, b"PING") {
            let connection = self.word(c, BUDDY_ARIES);
            let [code, text] = [8, 0xc].map(|offset| c.lw(self.event + offset));
            let args = [connection, sx(tag(b"PING")), code, text, u64::MAX];
            call_wide(c, PROTO_ARIES_SEND, args)?;
        }
        if self.is(c, b"AUTH") {
            // After a login that took too long nobody waits. The original called address 0 then.
            self.notify_as(c, BUDDY_STATE_FN, b"auth")?;
            let code = self.code(c);
            c.sw(self.at(BUDDY_LOGIN_DEADLINE), 0);
            if code != 0 {
                call_wide(c, BUDDY_API_DISCONNECT, [self.api])?;
            }
        }
        if self.is(c, b"RECV") && self.word(c, BUDDY_MESSAGE_FN) != 0 {
            call_wide(c, BUDDY_API_DISPATCH_MESSAGE, [self.api, sx(self.event)])?;
        }
        if self.is(c, b"SEND") && self.notify_as(c, OP_SEND + OP_FN, b"send")? {
            c.sw(self.at(OP_SEND + OP_FN), 0);
        }
        if self.is(c, b"ADMN") {
            self.notify_as(c, BUDDY_MESSAGE_FN, b"admn")?;
        }
        // Whether the roster is complete: the block list comes last.
        let mut complete = false;
        if self.is(c, b"RGET") {
            const BLOCK_LIST: u64 = 2;
            let text = self.text(c);
            if number(c, text, KEY_ID) == BLOCK_LIST {
                let size = number(c, text, KEY_SIZE);
                c.sw(self.at(BUDDY_ROSTER_LEFT), size);
                complete = size == 0;
            }
        }
        let has_roster = |c: &mut Cpu| self.word(c, BUDDY_ROSTER_LIST) != 0;
        if self.is(c, b"ROST") && has_roster(c) {
            complete |= self.roster_entry(c)?;
        }
        if self.is(c, b"PGET") && has_roster(c) {
            self.presence(c)?;
        }
        if self.is(c, b"RADD") && has_roster(c) {
            self.added(c)?;
        }
        if self.is(c, b"RDEL") && self.word(c, OP_REMOVE + OP_FN) != 0 {
            let text = self.text(c);
            if number(c, text, KEY_ID) == self.word(c, OP_REMOVE + OP_ID) {
                self.notify_as(c, OP_REMOVE + OP_FN, b"delu")?;
                c.sw(self.at(OP_REMOVE + OP_FN), 0);
            }
        }
        if complete && self.word(c, BUDDY_ROSTER_FN) != 0 {
            self.set_event(c, [tag(b"endr"), 0, 0, 0]);
            self.notify(c, BUDDY_ROSTER_FN)?;
        }
        Ok(())
    }

    /// Where the player called `name` is in the roster, or 0.
    fn find(self, c: &mut Cpu, name: &[u8]) -> R<u64> {
        write_text(c, self.sp, name);
        let hash = self.word(c, BUDDY_ROSTER_HASH);
        call_wide(c, LOBBY_HASH_FIND_STR, [hash, sx(self.sp)])
    }

    fn entry_at(self, c: &mut Cpu, node: u64) -> R<u64> {
        let list = self.word(c, BUDDY_ROSTER_LIST);
        call_wide(c, LOBBY_LIST_GET_DATA, [list, node])
    }

    fn roster_changed(self, c: &mut Cpu) -> R<()> {
        let list = self.word(c, BUDDY_ROSTER_LIST);
        call_wide(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
        Ok(())
    }

    /// `ROST`: a player of the buddy or the block list. True for the last one of the block list.
    fn roster_entry(self, c: &mut Cpu) -> R<bool> {
        let text = self.text(c);
        let mut last = false;
        let list = match number(c, text, KEY_ID) {
            1 => IS_BUDDY,
            2 => {
                let left = self.word(c, BUDDY_ROSTER_LEFT) as u32;
                let left = left.wrapping_sub(1);
                c.sw(self.at(BUDDY_ROSTER_LEFT), sx(left));
                last = left == 0;
                IS_BLOCKED
            }
            _ => 0,
        };
        let name = user_name(c, text, KEY_USER);
        if self.word(c, BUDDY_ACCEPT_DOTTED) == 0 && name.contains(&b'.') {
            return Ok(last);
        }
        let mut node = self.find(c, &name)?;
        if node == 0 {
            let entry = call_wide(c, LOBBY_MEM_ALLOC, [ENTRY_SIZE.into()])?;
            call_wide(c, MEMSET, [entry, 0, ENTRY_SIZE.into()])?;
            write_text(c, entry as u32, &name);
            let list = self.word(c, BUDDY_ROSTER_LIST);
            node = call_wide(c, LOBBY_LIST_ADD, [list, entry])?;
            let hash = self.word(c, BUDDY_ROSTER_HASH);
            call_wide(c, LOBBY_HASH_ADD_STR, [hash, entry, node])?;
        }
        if node == 0 {
            return Ok(last);
        }
        let entry = self.entry_at(c, node)? as u32;
        if entry == 0 {
            return Ok(last);
        }
        let group = tag_field_find(c, text, KEY_GROUP);
        let to = entry.wrapping_add(ENTRY_GROUP);
        tag_field_get_string(c, group, to, ENTRY_NAME_SIZE.into(), NO_TEXT)?;
        if list != 0 {
            let flags = entry.wrapping_add(ENTRY_FLAGS);
            let old = c.lw(flags);
            c.sw(flags, (old | list) & !IS_TEMPORARY);
        }
        Ok(last)
    }

    /// `PGET`: what a player of the roster does now.
    fn presence(self, c: &mut Cpu) -> R<()> {
        const COPY_HEADS: [u32; 2] = [0x003f_1e7c, 0x003f_1e24];
        let text = self.text(c);
        let name = user_name(c, text, KEY_USER);
        let node = self.find(c, &name)?;
        if node == 0 {
            return Ok(());
        }
        let entry = self.entry_at(c, node)?;
        let at = |offset: u32| (entry as u32).wrapping_add(offset);
        let [aligned, unaligned] = COPY_HEADS;
        let head = if entry & 7 == 0 { aligned } else { unaligned };
        let before = read_record(c, at(0), ENTRY_SIZE, head);
        let args = [self.api, sx(self.event), entry];
        call_wide(c, BUDDY_API_PARSE_PRESENCE, args)?;
        let same = (at(0)..)
            .zip(&before)
            .all(|(at, &byte)| c.lbu(at) as u8 == byte);
        if same {
            return Ok(());
        }
        self.roster_changed(c)?;
        let show = c.lb(at(ENTRY_SHOW));
        let [product, name, language] =
            [ENTRY_PRODUCT, ENTRY_PRODUCT_NAME, ENTRY_LANGUAGE].map(|offset| sx(at(offset)));
        let format = sx(PRESENCE_FORMAT);
        let args = [self.api, format, entry, show, product, name, language];
        call_wide(c, BUDDY_API_DEBUG_PRINTF, args)?;
        Ok(())
    }

    /// `RADD`: the answer to a request to add a player. The server can correct the name.
    fn added(self, c: &mut Cpu) -> R<()> {
        const ENTRY_HEAD: u32 = 0x003f_1f90;
        const REFUSED: u32 = -2i32 as u32;
        let text = self.text(c);
        c.sw(self.event, sx(tag(b"addu")));
        let ident = number(c, text, KEY_ID);
        let mut index = 0;
        let entry = loop {
            let list = self.word(c, BUDDY_ROSTER_LIST);
            let entry = call_wide(c, LOBBY_LIST_GET_AT, [list, sx(index)])?;
            if entry == 0 {
                return self.roster_changed(c);
            }
            poll(c, ENTRY_HEAD);
            let [flags, id] =
                [ENTRY_FLAGS, ENTRY_OP_ID].map(|field| c.lw((entry as u32).wrapping_add(field)));
            if flags & IS_ADDING != 0 && id == ident {
                break entry;
            }
            index += 1;
        };
        let tell = |c: &mut Cpu, code: u32| -> R<()> {
            let callback = self.word(c, OP_ADD + OP_FN);
            if callback != 0 {
                c.sw(self.event + 8, sx(code));
                c.sw(self.event + 0xc, entry);
                let arg = self.word(c, OP_ADD + OP_FN - 4);
                c.g[V0][0] = if code == 0 { callback } else { sx(code) };
                call_wide(c, callback as u32, [self.api, sx(self.event), arg])?;
            }
            Ok(())
        };
        if self.code(c) != 0 {
            tell(c, REFUSED)?;
            let hash = self.word(c, BUDDY_ROSTER_HASH);
            let node = call_wide(c, LOBBY_HASH_DEL_STR, [hash, entry])?;
            let list = self.word(c, BUDDY_ROSTER_LIST);
            call_wide(c, LOBBY_LIST_REMOVE, [list, node])?;
            call_wide(c, LOBBY_MEM_FREE, [entry])?;
            return self.roster_changed(c);
        }
        let name = user_name(c, text, KEY_FUSR);
        if !name.is_empty() {
            let hash = self.word(c, BUDDY_ROSTER_HASH);
            let node = call_wide(c, LOBBY_HASH_DEL_STR, [hash, entry])?;
            write_text(c, self.sp, &name);
            tag_field_strnzcpy(c, entry as u32, ENTRY_NAME_SIZE, self.sp);
            let hash = self.word(c, BUDDY_ROSTER_HASH);
            call_wide(c, LOBBY_HASH_ADD_STR, [hash, entry, node])?;
        }
        tell(c, 0)?;
        let field = |offset: u32| (entry as u32).wrapping_add(offset);
        let flags = c.lw(field(ENTRY_FLAGS));
        c.sw(field(ENTRY_OP_ID), 0);
        c.sw(field(ENTRY_FLAGS), flags ^ IS_ADDING);
        self.roster_changed(c)
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_dirty_rpc_call(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_call(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_u64(c, ra, r);
}

fn a_dirty_rpc_init_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_init_request(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_buddy_api_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_process(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// BuddyApi_Process called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_process(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f17d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_process)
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
        let r = buddy_api_process(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DirtyRpc_InitRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dirty_rpc_init_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f4c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dirty_rpc_init_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dirty_rpc_init_request(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_17d8, a_buddy_api_process, "BuddyApi_Process"),
    (0x003f_4c68, a_dirty_rpc_call, "DirtyRpc_Call"),
    (
        0x003f_4c98,
        a_dirty_rpc_init_request,
        "DirtyRpc_InitRequest",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, SP as STACK};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP as SP_REG, T0, T1, T2, T3, V0};

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `buddyapi_4`).
    const GATE: u32 = DATA + 0x2730;
    const MAGIC: u32 = 0x5e21_0004;

    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10300;

    const CLIENTS: u32 = DATA + 0x21000;
    const REQ: u32 = DATA + 0x22000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated!(
        fake_003f4528,
        s14,
        OVERRIDE_003F4528,
        f_003f4528__generated,
        |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let v = c.g[r][0];
                c.bus.write64(JOURNAL + 8 * i as u32, v);
            }
            let sp = c.g[SP_REG][0] as u32;
            let w0 = c.lw(sp);
            let w8 = c.lw(sp.wrapping_add(8));
            let w16 = c.lw(sp.wrapping_add(0x10));
            c.bus.write64(JOURNAL + 0x40, w0);
            c.bus.write64(JOURNAL + 0x48, w8);
            c.bus.write64(JOURNAL + 0x50, w16);
            c.g[V0][0] = 0x0123_4567_89ab_cdef;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_fake {
                ($name:ident, $shard:ident, $slot:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                    );
                };
            }
            hook_fake!(fake_003f4528, s14, OVERRIDE_003F4528);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- DirtyRpc_Call boundary. ---------------------------------------------------------------

    fn new_dirty_rpc_call(c: &mut Cpu) {
        a_dirty_rpc_call(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn dirty_rpc_call_boundary() {
        // Branches: whole-register forwarding of a0-a3 and t0-t3, caller stack words +0/+8 and a3
        // at +0x10, whole 64-bit v0 pass-through. The fake DirtyRpc_Send journals every forwarded
        // lane and the three stack words into RAM so the boundary oracle checks them.
        fakes::boundary(new_dirty_rpc_call, 24, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f4c68, 0);
            c.pc = 0x003f_4c68;
            c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
            put32(c, STACK, r.next_u32());
            put32(c, STACK + 8, r.next_u32());
            put32(c, STACK + 0x10, r.next_u32());
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let lo = r.next_u32();
                let hi = if i == 3 || (seed + i as u32) % 3 == 0 {
                    r.next_u32()
                } else if (seed + i as u32) & 1 == 0 {
                    0
                } else {
                    u32::MAX
                };
                c.g[reg][0] = (hi as u64) << 32 | lo as u64;
            }
            arm(c);
        });
    }

    // --- DirtyRpc_InitRequest boundary. --------------------------------------------------------

    fn new_dirty_rpc_init_request(c: &mut Cpu) {
        a_dirty_rpc_init_request(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn dirty_rpc_init_request_boundary() {
        // Branches: cached entry accepted (return 0); stale on module mismatch, function-tag
        // mismatch, negative index, index >= 129, entry id mismatch, entry module mismatch;
        // client table empty (return -1); table walk skips mismatched module tags and a matching
        // module with wrong function tag, matches a function tag and copies the entry index and
        // id (return 1), or exhausts (return -1); whole 64-bit module/func tag comparisons
        // (noncanonical high words), idx 128 boundary and high-word pointer bits ignored.
        fakes::boundary_mapped(
            new_dirty_rpc_init_request,
            128,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f4c98, 0);
                c.pc = 0x003f_4c98;
                c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
                for i in 0..16u32 {
                    put32(c, CLIENTS + 4 * i, 0);
                }
                for i in 0..4u32 {
                    put32(c, REQ + 4 * i, 0);
                }
                let mods = [0x1111u32, 0x2222, 0x3333, 0x4444];
                let funcs = [0xaaaa_u32, 0xbbbb, 0xcccc, 0xdddd];
                for i in 0..4u32 {
                    let e = CLIENTS + i * CLIENT_SIZE;
                    put32(c, e + CLIENT_INDEX, i + 1);
                    put32(c, e + CLIENT_SERVER, mods[i as usize]);
                    put32(c, e + CLIENT_KEY, funcs[i as usize]);
                    put32(c, e + CLIENT_ID, 0x100 + i);
                    // The same client outside the table.
                    let e = CLIENTS - (i + 1) * CLIENT_SIZE;
                    put32(c, e + CLIENT_INDEX, 0x40 + i);
                    put32(c, e + CLIENT_SERVER, mods[i as usize]);
                    put32(c, e + CLIENT_KEY, funcs[i as usize]);
                    put32(c, e + CLIENT_ID, 0x200 + i);
                }
                // An index that needs the whole word.
                put32(c, CLIENTS + CLIENT_SIZE + CLIENT_INDEX, 0x1_0002);
                let case = seed % 16;
                let mut n_entries = 3u32;
                let mut req_idx = 0u32;
                let mut req_server = mods[0];
                let mut req_key = funcs[0];
                let mut req_id = 0x100u32;
                let mut module_tag = mods[0];
                let mut func_tag = funcs[0];
                let mut module_hi = 0u64;
                let mut func_hi = 0u64;
                let mut req_hi = 0u64;
                let mut custom_beg: Option<u32> = None;
                match case {
                    0 => {} // cached accepted
                    1 => {
                        // cached module mismatch -> search finds entry 1
                        req_server = mods[0];
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_idx = 0;
                    }
                    2 => {
                        // cached key mismatch -> search finds entry 1
                        req_server = mods[1];
                        req_key = funcs[0];
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_idx = 1;
                    }
                    3 => {
                        // stale by negative cached index -> search finds entry 0
                        req_idx = 0xffff_ffff;
                    }
                    4 => {
                        // stale by index 129 -> search finds entry 0
                        req_idx = 129;
                    }
                    5 => {
                        // cached entry's id word mismatch -> search finds entry 0
                        req_id = 0x999;
                    }
                    6 => {
                        // cached entry's module word mismatch -> search misses
                        put32(c, CLIENTS + CLIENT_SERVER, 0x7777);
                    }
                    7 => {
                        // search: empty table -> -1
                        n_entries = 0;
                        req_server = 0;
                        module_tag = 0x5555;
                        func_tag = 0x5555;
                        req_idx = 0;
                    }
                    8 => {
                        // search: match on entry 2 (skip 0 and 1)
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[2];
                        func_tag = funcs[2];
                    }
                    9 => {
                        // search: same module, wrong func, then end -> -1
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[1];
                        func_tag = 0x9999;
                    }
                    10 => {
                        // high-word module tag mismatch (whole-register compare) -> -1
                        req_server = 0;
                        req_idx = 0;
                        module_hi = 0x1_0000_0000u64;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                    }
                    11 => {
                        // high-word func tag mismatch, stored low word matches entry 0 -> 1
                        module_tag = mods[0];
                        func_hi = 0x2_0000_0000u64;
                        func_tag = funcs[0];
                    }
                    12 => {
                        // high-word pointer bits ignored by address casts; cached accept
                        req_idx = 1;
                        req_server = mods[1];
                        req_key = funcs[1];
                        req_id = 0x101;
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_hi = 0xdead_beef_0000_0000u64;
                    }
                    13 => {
                        // search match entry 0 copies index and id
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                    }
                    14 => {
                        // idx 128 boundary accepted, custom table base
                        req_idx = 128;
                        req_server = mods[0];
                        req_key = funcs[0];
                        req_id = 0x100;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                        custom_beg = Some(CLIENTS.wrapping_sub(128 * CLIENT_SIZE));
                    }
                    _ => {
                        // search: entry 0 same module/wrong func, entry 1 matches
                        put32(c, CLIENTS + CLIENT_SIZE + CLIENT_SERVER, mods[0]);
                        put32(c, CLIENTS + CLIENT_SIZE + CLIENT_KEY, funcs[1]);
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[0];
                        func_tag = funcs[1];
                    }
                }
                let beg = custom_beg.unwrap_or(CLIENTS);
                let end = if let Some(b) = custom_beg {
                    b + n_entries * CLIENT_SIZE
                } else {
                    CLIENTS + n_entries * CLIENT_SIZE
                };
                put32(c, DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS, beg);
                put32(c, DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS_END, end);
                put32(c, REQ + REQ_INDEX, req_idx);
                put32(c, REQ + REQ_SERVER, req_server);
                put32(c, REQ + REQ_KEY, req_key);
                put32(c, REQ + REQ_ID, req_id);
                c.g[A0][0] = req_hi | REQ as u64;
                c.g[A1][0] = module_tag as u64 | module_hi;
                c.g[A2][0] = func_tag as u64 | func_hi;
                c.g[A3][0] = 0;
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }
}

#[cfg(test)]
mod process_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::lobby_fakes::*;

    const API: u32 = LOBBY;
    const LOOKUP: u32 = LOBBY + 0x800;
    const ROSTER: u32 = 0x1111_0000;
    const NODE: u32 = 0x2222_0000;
    const NOW: u32 = 0x9000;

    /// The roster's entries, the second of them unaligned.
    const ENTRIES: [u32; 3] = [OBJECT, OBJECT + 0x204, OBJECT + 0x400];
    const REQUEST_ID: u32 = 7;

    fn entry(c: &mut Cpu) -> u64 {
        let index = c.g[A1][0] as usize;
        ENTRIES.get(index).map_or(0, |at| sx(*at))
    }

    /// Everything set, with nothing due: online, no lookup, a roster, every callback.
    fn idle(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
        let words = [
            (BUDDY_LOOKUP, 0),
            (BUDDY_ARIES, r.next_u32()),
            (BUDDY_STATE, STATE_ONLINE as u32),
            (BUDDY_LOGIN_DEADLINE, 0),
            (BUDDY_PORT, 10_901),
            (BUDDY_ACCEPT_DOTTED, 0),
            (BUDDY_PRESENCE_DUE, 0),
            (BUDDY_ROSTER_LIST, ROSTER),
            (BUDDY_MESSAGE_FN, TYPE_CALLBACK),
            (BUDDY_ROSTER_FN, ROSTER_CALLBACK),
            (BUDDY_ROSTER_LEFT, 2),
            (BUDDY_STATE_FN, TYPE_CALLBACK),
            (OP_ADD + OP_FN, TYPE_CALLBACK),
            (OP_ADD + OP_DEADLINE, 0),
            (OP_REMOVE + OP_FN, TYPE_CALLBACK),
            (OP_REMOVE + OP_DEADLINE, 0),
            (OP_REMOVE + OP_ID, 4),
            (OP_SEND + OP_FN, TYPE_CALLBACK),
            (OP_SEND + OP_DEADLINE, 0),
            (BUDDY_DEBUG_FN, 0),
        ];
        put(c, API, &words);
        put_text(c, API + BUDDY_LOGIN, b"USER=mac\tPASS=x");
        s.always(TICK, NOW.into());
        s.effect(BUDDY_SET_STATE, |c, _| {
            let state = c.g[A1][0] as u32;
            put(c, API, &[(BUDDY_STATE, state)]);
        });
        s.always(LIST_SORT, 0);
        packets(c, s, &[]);
        args(c, &[pointer(r, API)]);
    }

    fn process(seeds: u32, fixture: Fixture, exits: Exits) -> Row {
        Row {
            entry: 0x003f_17d8,
            table: TYPED,
            seeds,
            fixture,
            exits,
        }
    }

    const SORTED: u64 = 0x726f_0000;

    // --- The lookup, the deadlines and the end. ---

    fn connect(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        idle(c, r, s);
        put(
            c,
            LOOKUP,
            &[(4, r.next_u32()), (8, LOOKUP_DONE), (0xc, LOOKUP_FREE)],
        );
        let lookup = if seed % 8 == 1 { 0 } else { LOOKUP };
        let callback = if seed % 8 == 2 { 0 } else { TYPE_CALLBACK };
        // The deadline is not set, not over, over by one, and far over.
        let deadline = [0, NOW, NOW - 1, 1][(seed / 8 % 4) as usize];
        let words = [
            (BUDDY_LOOKUP, lookup),
            (BUDDY_STATE_FN, callback),
            (BUDDY_LOGIN_DEADLINE, deadline),
            (BUDDY_STATE, seed % 3),
        ];
        put(c, API, &words);
        let done = [0, 1, u64::MAX, 0x7fff_ffff, 1 << 63][(seed % 5) as usize];
        s.always(LOOKUP_DONE, done);
    }

    #[test]
    fn buddy_api_process_connects() {
        const HEAD: [u32; 2] = [TICK, NOP];
        check(process(
            120,
            connect,
            &[
                (&[HEAD[0], HEAD[1], PEEK, LIST_SORT], Some(SORTED)),
                (
                    &[
                        TICK,
                        NOP,
                        LOOKUP_DONE,
                        CONNECT,
                        BUDDY_PRINT,
                        BUDDY_SEND,
                        LOOKUP_FREE,
                        PEEK,
                        LIST_SORT,
                    ],
                    Some(SORTED),
                ),
                (
                    &[
                        TICK,
                        NOP,
                        LOOKUP_DONE,
                        BUDDY_SET_STATE,
                        LOOKUP_FREE,
                        PEEK,
                        LIST_SORT,
                    ],
                    Some(SORTED),
                ),
            ],
        ));
    }

    /// The deadlines of the three requests, and the presence.
    fn requests(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        idle(c, r, s);
        const DEADLINES: [u32; 4] = [0, NOW, NOW - 1, NOW + 1];
        for (n, op) in [OP_ADD, OP_REMOVE, OP_SEND].into_iter().enumerate() {
            let deadline = DEADLINES[(seed >> (2 * n)) as usize % 4];
            let callback = if (seed / 64 + n as u32) % 4 == 3 {
                0
            } else {
                TYPE_CALLBACK
            };
            let words = [
                (op, r.next_u32()),
                (op + 0xc, r.next_u32()),
                (op + OP_DEADLINE, deadline),
                (op + OP_FN, callback),
            ];
            put(c, API, &words);
        }
        let states = [5, 5, 5, 3, 6, 4, 5, 2];
        let words = [
            (BUDDY_STATE, states[(seed / 64 % 8) as usize]),
            (BUDDY_PRESENCE_DUE, DEADLINES[(seed / 7 % 4) as usize]),
        ];
        put(c, API, &words);
        if seed / 64 == 2 {
            // The presence can end the connection.
            s.effect(BUDDY_SEND_PRESENCE, |c, _| put(c, API, &[(BUDDY_STATE, 6)]));
        }
        s.always(LIST_SORT, [0, 1, u64::MAX][(seed % 3) as usize]);
        if seed % 5 == 4 {
            put(c, API, &[(BUDDY_ROSTER_FN, 0)]);
        }
    }

    #[test]
    fn buddy_api_process_ends_late_requests() {
        const LOST: &[u32] = &[
            TICK,
            NOP,
            UNCONNECT,
            BUDDY_SET_STATE,
            TYPE_CALLBACK,
            TYPE_CALLBACK,
            TYPE_CALLBACK,
            PEEK,
            LIST_SORT,
            ROSTER_CALLBACK,
        ];
        check(process(
            512,
            requests,
            &[
                (LOST, None),
                (&[TICK, NOP, PEEK], Some(0)),
                (&[TICK, NOP, BUDDY_SEND_PRESENCE, PEEK], Some(0)),
                (&[TICK, NOP, PEEK, LIST_SORT], Some(SORTED)),
            ],
        ));
    }

    // --- Packets. ---

    const BROKEN: u32 = 0xfefe_fefe;
    const SCENES: [&[Packet]; 32] = [
        &[(CONNECTED, u32::MAX, b"")],
        &[(CONNECTED, BROKEN, b"")],
        &[
            (CONNECTED, 5, b""),
            (b"NONE", u32::MAX, b""),
            (&[1, 2, 0xff, 0xff], u32::MAX, b""),
        ],
        &[(b"PING", 0, b"TIME=1"), (b"PING", 7, b"")],
        &[(b"AUTH", 0, b"")],
        &[(b"AUTH", 0x7573_6572, b"")],
        &[(b"RECV", 0, b"BODY=hello")],
        &[(b"SEND", 0, b"ID=1"), (b"SEND", 3, b"ID=2")],
        &[(b"ADMN", 1, b"BODY=x")],
        &[(b"RGET", 0, b"ID=2 SIZE=0")],
        &[(b"RGET", 0, b"ID=1 SIZE=0")],
        &[(b"RGET", 0, b"ID=2 SIZE=2"), (b"ROST", 0, b"ID=2 USER=zoe"), (b"ROST", 0, b"ID=2 USER=mac@x")],
        &[(b"RGET", 0, b"SIZE=0")],
        &[(b"ROST", 0, b"ID=1 USER=mac@ea.com/PS2 GROUP=team")],
        &[(b"ROST", 0, b"ID=2 USER=a.b GROUP=g"), (b"ROST", 0, b"ID=2 USER=c.d@e")],
        &[(b"ROST", 0, b"USER=zoe/ps2.x"), (b"ROST", 0, b"ID=3 USER=@")],
        &[(b"ROST", 0, b"ID=1 USER=a-name-of-more-than-thirty-one-characters GROUP=a-group-of-more-than-thirty-one-letters")],
        &[(b"ROST", 0, b"ID=1")],
        &[(b"PGET", 0, b"USER=mac@ea.com/PS2 SHOW=CHAT")],
        &[(b"PGET", 0, b"SHOW=DISC")],
        &[(b"RADD", 0, b"ID=7 FUSR=new.name@ea.com/x")],
        &[(b"RADD", 0, b"ID=7")],
        &[(b"RADD", 0, b"ID=7 FUSR=@ea.com")],
        &[(b"RADD", 0x6e6f_7573, b"ID=7 FUSR=new")],
        &[(b"RADD", 0, b"ID=9 FUSR=new")],
        &[(b"RADD", 0, b"ID=7 FUSR=a-corrected-name-of-more-than-31-letters")],
        &[(b"RDEL", 0, b"ID=4"), (b"RDEL", 0, b"ID=4")],
        &[(b"RDEL", 2, b"ID=5")],
        &[(b"ROST", 0, b"ID=2 USER=mac"), (b"RGET", 0, b"ID=2 SIZE=1")],
        &[(b"XXXX", 0, b"")],
        &[],
        &[(b"RADD", 0, b"FUSR=new")],
    ];

    fn packet(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        idle(c, r, s);
        packets(c, s, SCENES[(seed % 32) as usize]);
        put(c, API, &[(BUDDY_DEBUG_FN, seed / 256)]);
        for (n, at) in (0..).zip(ENTRIES) {
            // The second is one to add, and so is the third, by another request.
            let flags = [0x5, 0x1_0204, 0x10_0204 | 0x1_0000][n as usize];
            let id = [REQUEST_ID, REQUEST_ID, 0][n as usize];
            put(c, at, &[(ENTRY_FLAGS, flags), (ENTRY_OP_ID, id)]);
            put_text(c, at, [&b"mac"[..], b"zoe", b"kaori"][n as usize]);
        }
        s.reply(LIST_AT, entry);
        let variant = seed / 32 % 8;
        let node = if variant % 2 == 0 { sx(NODE) } else { 0 };
        s.always(HASH_FIND_NAME, node);
        let found = ENTRIES[(variant / 2 % 3) as usize];
        match variant {
            // Nobody listens.
            4 => {
                let callbacks = [BUDDY_MESSAGE_FN, BUDDY_ROSTER_FN]
                    .into_iter()
                    .chain([OP_ADD, OP_REMOVE, OP_SEND].map(|op| op + OP_FN));
                for callback in callbacks {
                    put(c, API, &[(callback, 0)]);
                }
            }
            // No roster.
            5 => put(c, API, &[(BUDDY_ROSTER_LIST, 0)]),
            // The roster takes names with a dot. Its list has no room.
            3 => {
                put(c, API, &[(BUDDY_ACCEPT_DOTTED, 1)]);
                s.always(LIST_ADD, 0);
            }
            7 => s.always(LIST_ADD, sx(NODE)),
            _ => {}
        }
        // An entry without data, which only the roster packets expect.
        let lists = SCENES[(seed % 32) as usize]
            .iter()
            .all(|packet| packet.0 != b"PGET");
        s.always(
            LIST_DATA,
            if variant == 6 && lists {
                0
            } else {
                pointer(r, found)
            },
        );
        if variant == 2 {
            // A callback that changes the packet that it is given.
            s.effect(TYPE_CALLBACK, |c, time| {
                let event = c.g[A1][0] as u32;
                let kind = [b"RECV", b"RDEL", b"AUTH"][time as usize % 3];
                put(c, event, &[(4, tag(kind)), (8, 3 * (time & 1))]);
            });
        }
        if variant != 0 {
            // Every byte of the entry counts, up to the last.
            let at = [0, 0xb7, 0x20, 0xa7][(variant / 2) as usize];
            s.effect(BUDDY_PRESENCE, move |c, _| {
                let at = c.g[A2][0] as u32 + at;
                let byte = c.bus.read8(at);
                c.bus.write8(at, byte ^ 0x81);
            });
        }
        s.always(LIST_SORT, u64::from(variant == 1));
    }

    #[test]
    fn buddy_api_process_handles_packets() {
        check(process(
            512,
            packet,
            &[
                (
                    &[TICK, NOP, PEEK, BUDDY_DISPATCH, RECEIVE, PEEK, LIST_SORT],
                    None,
                ),
                (
                    &[
                        TICK,
                        NOP,
                        PEEK,
                        HASH_FIND_NAME,
                        MEM_ALLOC,
                        CLEAR,
                        LIST_ADD,
                        HASH_ADD_NAME,
                        LIST_DATA,
                        RECEIVE,
                        PEEK,
                        LIST_SORT,
                        ROSTER_CALLBACK,
                    ],
                    None,
                ),
                (
                    &[
                        TICK,
                        NOP,
                        PEEK,
                        HASH_FIND_NAME,
                        LIST_DATA,
                        BUDDY_PRESENCE,
                        RECEIVE,
                        PEEK,
                        LIST_SORT,
                    ],
                    None,
                ),
            ],
        ));
    }

    /// Callbacks that change the connection and the state: both are read again after each.
    #[test]
    fn buddy_api_process_sees_changes() {
        // The state before and after the change: online, lost, and timed out.
        const STATES: [[u32; 2]; 4] = [[3, 5], [5, 3], [5, 6], [6, 5]];
        fn changes(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            idle(c, r, s);
            let [before, after] = STATES[seed as usize % STATES.len()];
            put(
                c,
                LOOKUP,
                &[(4, r.next_u32()), (8, LOOKUP_DONE), (0xc, LOOKUP_FREE)],
            );
            let words = [
                (BUDDY_LOOKUP, LOOKUP),
                (BUDDY_STATE, before),
                (BUDDY_PRESENCE_DUE, NOW),
                (OP_SEND + OP_DEADLINE, NOW - 1),
            ];
            put(c, API, &words);
            let change = |connection: u32| {
                move |c: &mut Cpu, time| {
                    let connection = (BUDDY_ARIES, connection + time);
                    put(c, API, &[connection, (BUDDY_STATE, after)]);
                }
            };
            let done = [1, 0, u64::MAX][seed as usize / 4 % 3];
            s.always(LOOKUP_DONE, done);
            s.effect(LOOKUP_DONE, change(0x5550_0000));
            s.effect(TYPE_CALLBACK, change(0x5560_0000));
            let sent: &[Packet] = &[
                (b"SEND", 0, b"ID=1"),
                (b"PING", 0, b"TIME=1"),
                (b"AUTH", 0, b""),
            ];
            // Nobody waits for the login after a failed lookup. The original calls address 0 then.
            let answered = if done == u64::MAX { 2 } else { 3 };
            packets(c, s, &sent[..answered]);
        }
        check(process(12, changes, &[]));
    }

    /// An answer to a login that took too long comes when nobody waits for it any more.
    #[test]
    fn buddy_api_process_takes_a_late_login() {
        fn late(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            idle(c, r, s);
            packets(c, s, &[(b"AUTH", seed, b"")]);
            put(c, API, &[(BUDDY_LOGIN_DEADLINE, NOW - 1)]);
        }
        const TIMED_OUT: [u32; 6] = [
            TICK,
            NOP,
            BUDDY_SET_STATE,
            TYPE_CALLBACK,
            TYPE_CALLBACK,
            TYPE_CALLBACK,
        ];
        for (seed, answer) in [(0, &[][..]), (1, &[0x003f_0b50])] {
            let (outcome, mut c) = alone(process(2, late, &[]), seed);
            let targets: Vec<_> = outcome.calls.iter().map(|call| call.target).collect();
            let end = [RECEIVE, PEEK, LIST_SORT];
            assert_eq!(targets, [&TIMED_OUT, &[PEEK][..], answer, &end].concat());
            assert_eq!(c.bus.read32(API + BUDDY_LOGIN_DEADLINE), 0);
        }
    }
}

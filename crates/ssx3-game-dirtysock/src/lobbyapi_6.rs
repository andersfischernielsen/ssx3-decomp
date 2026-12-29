//! `lobbyapi_6` (dirtysock): `LobbyApi_Update` (0x003e95c8), which keeps the lobby connection
//! going and handles the server's packets, native.
//!
//! The `LobbyApi` object, its lists and their entries stay in guest RAM. So does the text of a
//! packet, which is read where the connection received it.
//!
//! The records, event, request and packet words it gives its callees are guest memory lent with
//! `scratch::lend` in the old frame's layout.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers, stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::buddyapi::guest_text;
use crate::buddyapi_4::tag;
use crate::call::Unwound;
use crate::lobbyapi_2::{set_ping_text, set_room_count};
use crate::lobbyapi_3::{NO_TEXT, notify};
use crate::lobbyapi_4::{SNAPSHOT_LISTS, clear_list};
use crate::tags::{TagRecord, strnzcpy_value, tag_field_find, write_text};
use crate::tags_2::poll;
use crate::tags_3::{
    string_value, tag_field_decode_hex, tag_field_get_address, tag_field_get_flags,
    tag_field_get_number, tag_field_get_string,
};
use crate::tags_4::tag_field_get_date;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const PROTO_ARIES_STATUS: u32 = 0x003f_57c8;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_PEEK: u32 = 0x003f_5a70;
const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const LOBBY_API_POP_REQUEST: u32 = 0x003e_77f0;
const LOBBY_API_UPDATE_ROOM_COUNT: u32 = 0x003e_7b00;
const LOBBY_API_SORT_LISTS: u32 = 0x003e_7ba0;
const LOBBY_API_PROCESS_PINGS: u32 = 0x003e_7c40;
const LOBBY_API_TERMINATE: u32 = 0x003e_7f70;
const LOBBY_API_PING_SERVER: u32 = 0x003e_9590;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_LIST_UPDATE: u32 = 0x003e_e3e0;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_HASH_ADD_INT: u32 = 0x003e_eda0;
const LOBBY_HASH_FIND_INT: u32 = 0x003e_eee8;
const LOBBY_HASH_DEL_INT: u32 = 0x003e_ef40;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;

// --- The lobby object. -------------------------------------------------------------------------

const CONNECTION: u32 = 0x00;
/// What changed, for `LobbyApi_GetEvent`.
const CHANGES: u32 = 0x08;
const STATE: u32 = 0x0c;
const DEADLINE: u32 = 0x10;
const LAST_UPDATE: u32 = 0x14;
/// When the server is pinged next, and what the last ping took, or -1.
const NEXT_SERVER_PING: u32 = 0x18;
const SERVER_PING: u32 = 0x1c;
const SERVER_KEY: u32 = 0x24;
const ACCOUNT_NAME: u32 = 0x134;
const PERSONA_NAME: u32 = 0x174;
const OWN_FLAGS: u32 = 0x1b4;
const ROOM: u32 = 0x1b8;
const ROOM_FLAGS: u32 = 0x1bc;
const ROOM_NAME: u32 = 0x1c0;
const SESSION: u32 = 0x200;
/// The lists: a hash and a list each.
const ROOM_LIST: u32 = 0x310;
const USER_LIST: u32 = 0x324;
const RANK_LIST: u32 = 0x338;
const LIST_SIZE: u32 = 0x14;
const PEER_PORT: u32 = 0x3b0;
const PEER_ADDRESS: u32 = 0x3b4;
const DOWN_TEXT: u32 = 0x3b8;
const SESSION_NUMBER: u32 = 0x4b8;
const MASK: u32 = 0x4bc;
const OWN_ADDRESS: u32 = 0x4fc;
const LOCAL_ADDRESS: u32 = 0x500;
const MORE: u32 = 0x504;
const SNAPSHOT_LIST: u32 = 0x508;
const SNAPSHOTS: u32 = 0x50c;
const SLOTS: u32 = 0x510;
/// The callbacks, each with its argument behind it.
const PACKET_CALLBACK: u32 = 0x514;
const MESSAGE_CALLBACK: u32 = 0x51c;
const STATE_CALLBACK: u32 = 0x52c;
const PLAY_CALLBACK: u32 = 0x534;

/// Bits of [`CHANGES`].
const HAS_KEY: u32 = 0x1;
const LOGGED_IN: u32 = 0x2;
const ROOM_CHANGED: u32 = 0x8;
const ROOMS_CHANGED: u32 = 0x20;
const USERS_CHANGED: u32 = 0x40;
const RANKS_CHANGED: u32 = 0x80;
const PLAY_CHANGED: u32 = 0x200;
const SERVER_DOWN: u32 = 0x400;

/// How a terminated connection is reported, for `LobbyApi_Terminate`.
const END_LOST: u64 = 0x800;
const END_LOGIN: u64 = 0x2;
/// The code of a connection that broke.
const BROKEN: u32 = 0xfefe_fefe;
/// The kind and the code of a connection that stands.
const CONNECTED: u32 = u32::MAX;

const KEY_NAME: u32 = 0x004a_4880;
const KEY_ADDR: u32 = 0x004a_4890;
const KEY_MASK: u32 = 0x004a_48e0;
const KEY_CHAN: u32 = 0x004a_48e8;
const KEY_TIME: u32 = 0x004a_4908;
const KEY_DIRECT: u32 = 0x004a_4910;
const KEY_PORT: u32 = 0x004a_4918;
const KEY_SESS: u32 = 0x004a_4920;
const KEY_DOWN: u32 = 0x004a_4928;
const KEY_SKEY: u32 = 0x004a_4930;
const KEY_MORE: u32 = 0x004a_4938;
const KEY_SLOTS: u32 = 0x004a_4940;
const KEY_PERS: u32 = 0x004a_4948;
const KEY_SELF: u32 = 0x004a_4950;
const KEY_HOST: u32 = 0x004a_4958;
const KEY_OPPO: u32 = 0x004a_4960;
const KEY_P1: u32 = 0x004a_4968;
const KEY_P2: u32 = 0x004a_4970;
const KEY_P3: u32 = 0x004a_4978;
const KEY_P4: u32 = 0x004a_4980;
const KEY_AUTH: u32 = 0x004a_4988;
const KEY_FROM: u32 = 0x004a_4990;
const KEY_SEED: u32 = 0x004a_4998;
const KEY_WHEN: u32 = 0x004a_49a0;
const KEY_F: u32 = 0x004a_49a8;
const KEY_N: u32 = 0x004a_49b0;
const KEY_RI: u32 = 0x004a_49b8;
const KEY_RT: u32 = 0x004a_49c0;
const KEY_R: u32 = 0x004a_49c8;
const KEY_RF: u32 = 0x004a_49d0;
const KEY_I: u32 = 0x004a_49d8;
const KEY_H: u32 = 0x004a_49e0;
const KEY_A: u32 = 0x004a_49e8;
const KEY_T: u32 = 0x004a_49f0;
const KEY_L: u32 = 0x004a_49f8;
const KEY_P: u32 = 0x004a_4a10;
const KEY_Z: u32 = 0x004a_4a28;
const KEY_S: u32 = 0x004a_4a30;
const KEY_X: u32 = 0x004a_4a38;
const KEY_D: u32 = 0x004a_4a40;
const KEY_LIDENT: u32 = 0x004a_4a48;
const KEY_LCOUNT: u32 = 0x004a_4a50;
const KEY_IDENT: u32 = 0x004a_4a58;
const KEY_COUNT: u32 = 0x004a_4a60;
const KEY_FLAGS: u32 = 0x004a_4a68;
const CONNECTING_FORMAT: u32 = 0x0049_5f30;
const PUBLIC_KEY: u32 = 0x0049_5fb0;

// --- LobbyApi_Update. --------------------------------------------------------------------------

/// The guest memory `LobbyApi_Update` lends (the old frame's size) and the offsets in it.
const FRAME: u32 = 0x420;
const LENT_EVENT: u32 = 0x100;
const LENT_REQUEST: u32 = 0x110;
const LENT_PACKET: u32 = 0x360;
const RECORD_SIZE: u32 = 0x100;

/// `void LobbyApi_Update(LobbyApi* api)` (0x3e95c8): end a connection whose time is up, handle
/// the replies to pings and the server's packets, sort the lists and ping the server every 30 s.
/// The return value is what the original leaves in `v0`.
pub fn lobby_api_update(c: &mut Cpu, api: u64) -> R<u64> {
    const PACKET_HEAD: u32 = 0x003e_96b0;
    /// The ms that a server may stay silent, and between two pings.
    const TIME_LIMIT: u32 = 60_000;
    const PING_INTERVAL: u32 = 30_000;
    /// A game that stood still for longer than this gets the time back.
    const LONGEST_UPDATE: i64 = 5000;
    let at = |offset: u32| (api as u32).wrapping_add(offset);
    // Every part of the old frame is lent to a callee, at its old offset: the records sent
    // (`ProtoAriesSend`), the event (the callbacks), the request record (`LobbyApi_PopRequest`,
    // which fills it) and the packet's three words (`ProtoAriesPeek`, which fills them).
    lend(c, FRAME, |c, sp| -> R<u64> {
        let connection = c.lw(at(CONNECTION));
        if connection == 0 {
            return Ok(c.g[V0][0]);
        }
        let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
        if c.lw(at(STATE)) as u32 != tag(b"offl") {
            let last = c.lw(at(LAST_UPDATE)) as u32;
            let gap = (now as u32).wrapping_sub(last);
            if last != 0 && sx(gap) as i64 > LONGEST_UPDATE {
                let deadline = c.lw(at(DEADLINE)) as u32;
                c.sw(at(DEADLINE), sx(deadline.wrapping_add(gap)));
            }
            let left = (c.lw(at(DEADLINE)) as u32).wrapping_sub(now as u32);
            if (left as i32) < 0 {
                let args = [api, sx(tag(b"time")), END_LOST];
                call_wide(c, LOBBY_API_TERMINATE, args)?;
            }
        }
        c.sw(at(LAST_UPDATE), now);
        let state = c.lw(at(STATE));
        if [tag(b"term"), tag(b"offl")].contains(&(state as u32)) {
            return Ok(state);
        }

        call_wide(c, LOBBY_API_PROCESS_PINGS, [api])?;
        let lobby = Lobby { api, sp, now };
        let packet_at = [0, 4, 8].map(|offset| sp + LENT_PACKET + offset);
        loop {
            let connection = c.lw(at(CONNECTION));
            let [kind_at, code_at, text_at] = packet_at.map(sx);
            let args = [connection, kind_at, code_at, text_at];
            let size = call_wide(c, PROTO_ARIES_PEEK, args)?;
            if (size as i64) < 0 {
                break;
            }
            poll(c, PACKET_HEAD);
            c.sw(at(DEADLINE), sx((now as u32).wrapping_add(TIME_LIMIT)));
            let packet @ [kind, code, text] = packet_at.map(|at| c.lw(at) as u32);
            if kind == tag(b"~png") {
                lobby.answer_ping(c, packet, size)?;
            } else if !lobby.handle(c, kind, code, text)? {
                break;
            }
            let connection = c.lw(at(CONNECTION));
            call_wide(c, PROTO_ARIES_RECV, [connection, 0, 0, 0, 0])?;
        }

        call_wide(c, LOBBY_API_SORT_LISTS, [api])?;
        let next = c.lw(at(NEXT_SERVER_PING));
        if next == 0 {
            return Ok(0);
        }
        if now < next {
            return Ok(1);
        }
        call_wide(c, LOBBY_API_PING_SERVER, [api])?;
        let next = sx((now as u32).wrapping_add(PING_INTERVAL));
        c.sw(at(NEXT_SERVER_PING), next);
        Ok(next)
    })
}

/// A lobby during an update: the object, the update's lent memory and its time.
#[derive(Clone, Copy)]
struct Lobby {
    api: u64,
    sp: u32,
    now: u64,
}

fn number(c: &mut Cpu, text: u32, key: u32, default: u64) -> u64 {
    let field = tag_field_find(c, text, key);
    tag_field_get_number(c, field, default)
}

fn flags(c: &mut Cpu, text: u32, key: u32, default: u64) -> u64 {
    let field = tag_field_find(c, text, key);
    tag_field_get_flags(c, field, default)
}

fn address(c: &mut Cpu, text: u32, key: u32) -> u64 {
    let field = tag_field_find(c, text, key);
    tag_field_get_address(c, field, 0)
}

/// Store the text of `key`, or an empty one, in the `size` bytes at `to`.
fn store_text(c: &mut Cpu, text: u32, key: u32, to: u32, size: i64) -> R<()> {
    let field = tag_field_find(c, text, key);
    tag_field_get_string(c, field, to, size, NO_TEXT)?;
    Ok(())
}

impl Lobby {
    fn at(self, offset: u32) -> u32 {
        (self.api as u32).wrapping_add(offset)
    }

    /// Note a change for the game to pick up.
    fn changed(self, c: &mut Cpu, bits: u32) {
        let old = c.lw(self.at(CHANGES)) as u32;
        c.sw(self.at(CHANGES), sx(old | bits));
    }

    fn set_state(self, c: &mut Cpu, state: &[u8; 4]) {
        c.sw(self.at(STATE), sx(tag(state)));
    }

    /// Give `event` to the callback at `field`, if there is one.
    fn notify(self, c: &mut Cpu, field: u32, event: [u32; 4]) -> R<()> {
        let callback = c.lw(self.at(field));
        if callback != 0 {
            let arg = c.lw(self.at(field + 4));
            notify(c, self.api, self.sp + LENT_EVENT, event, callback, arg)?;
        }
        Ok(())
    }

    fn send(self, c: &mut Cpu, kind: &[u8; 4], record: &TagRecord) -> R<()> {
        record.lend(c, self.sp);
        let connection = c.lw(self.at(CONNECTION));
        let args = [connection, sx(tag(kind)), 0, sx(self.sp), u64::MAX];
        call_wide(c, PROTO_ARIES_SEND, args)?;
        Ok(())
    }

    fn terminate(self, c: &mut Cpu, reason: u32, how: u64) -> R<()> {
        call_wide(c, LOBBY_API_TERMINATE, [self.api, sx(reason), how])?;
        Ok(())
    }

    fn update_room_count(self, c: &mut Cpu, room: u64, count: u64) -> R<()> {
        call_wide(c, LOBBY_API_UPDATE_ROOM_COUNT, [self.api, room, count])?;
        Ok(())
    }

    /// The server's ping goes back to it, with what our last ping took if we know that.
    fn answer_ping(self, c: &mut Cpu, [kind, code, text]: [u32; 3], size: u64) -> R<()> {
        let [mut text, mut size] = [sx(text), size];
        if c.lw(self.at(SERVER_PING)) != u64::MAX {
            let mut bytes = strnzcpy_value(c, RECORD_SIZE, text as u32);
            bytes.pop();
            let mut record = TagRecord::Owned {
                bytes,
                limit: RECORD_SIZE as usize,
            };
            let time = c.lw(self.at(SERVER_PING));
            record.set_number(c, KEY_TIME.into(), time)?;
            record.lend(c, self.sp);
            [text, size] = [sx(self.sp), u64::MAX];
        }
        let connection = c.lw(self.at(CONNECTION));
        let args = [connection, sx(kind), sx(code), text, size];
        call_wide(c, PROTO_ARIES_SEND, args)?;
        Ok(())
    }

    /// Handle a packet. False when a new connection takes the place of the one it came from.
    fn handle(self, c: &mut Cpu, mut kind: u32, mut code: u32, text: u32) -> R<bool> {
        let event = self.sp + LENT_EVENT;
        let words = [0, kind, code, text];
        for (word, at) in words.into_iter().zip((event..).step_by(4)) {
            c.sw(at, sx(word));
        }
        let callback = c.lw(self.at(PACKET_CALLBACK));
        if callback != 0 {
            let arg = c.lw(self.at(PACKET_CALLBACK + 4));
            call_wide(c, callback as u32, [self.api, sx(event), arg])?;
        }
        const REQUEST_CALLBACK: u32 = 0x38;
        let request = self.sp + LENT_REQUEST;
        let args = [self.api, sx(request), sx(kind)];
        call_wide(c, LOBBY_API_POP_REQUEST, args)?;
        let callback = c.lw(request + REQUEST_CALLBACK);
        if callback != 0 {
            let arg = c.lw(request + REQUEST_CALLBACK + 4);
            call_wide(c, callback as u32, [self.api, sx(event), arg])?;
        }

        if c.lw(self.at(STATE)) as u32 == tag(b"rdir") {
            if kind == tag(b"@dir") && self.redirect(c, text)? {
                return Ok(false);
            }
            kind = 0;
        }
        if [kind, code] == [CONNECTED; 2] {
            const PUBLIC_KEY_SIZE: u64 = 10;
            let mut record = TagRecord::new(RECORD_SIZE);
            record.set_binary(c, KEY_SKEY.into(), PUBLIC_KEY.into(), PUBLIC_KEY_SIZE)?;
            self.send(c, b"skey", &record)?;
            c.sw(self.at(MORE), 1);
            self.set_state(c, b"skey");
            [kind, code] = [tag(b"conn"), 0];
        }
        let keyed = [tag(b"skey"), tag(b"sele")].contains(&kind) && code == 0;
        if keyed && c.lw(self.at(STATE)) as u32 == tag(b"skey") {
            if kind == tag(b"skey") {
                let key = tag_field_find(c, text, KEY_SKEY);
                tag_field_decode_hex(c, key, self.at(SERVER_KEY), 0x10);
            }
            kind = tag(b"conn");
            self.changed(c, HAS_KEY);
            self.set_state(c, b"idle");
            c.sw(self.at(NEXT_SERVER_PING), self.now);
            self.notify(c, STATE_CALLBACK, [3, kind, 0, 0])?;
        }
        if [kind, code] == [CONNECTED, BROKEN] && c.lw(self.at(STATE)) as u32 != tag(b"conn") {
            self.terminate(c, BROKEN, END_LOST)?;
        }
        if code == tag(b"auth") {
            self.terminate(c, code, END_LOGIN)?;
        }
        self.dispatch(c, kind, code, text)?;
        Ok(true)
    }

    /// The server names the one to use. False when it is down.
    fn redirect(self, c: &mut Cpu, text: u32) -> R<bool> {
        let status = |c: &mut Cpu, what: &[u8; 4]| {
            let connection = c.lw(self.at(CONNECTION));
            call_wide(c, PROTO_ARIES_STATUS, [connection, sx(tag(what))])
        };
        let port = status(c, b"lprt")?;
        let own = status(c, b"ladr")?;
        c.sw(self.at(LOCAL_ADDRESS), own);
        // `DIRECT` stays with the server that we are connected to.
        if tag_field_find(c, text, KEY_DIRECT) == 0 {
            let to = address(c, text, KEY_ADDR);
            c.sw(self.at(PEER_ADDRESS), to);
            let to = number(c, text, KEY_PORT, 0);
            c.sw(self.at(PEER_PORT), to);
        }
        let session = number(c, text, KEY_SESS, 0);
        c.sw(self.at(SESSION_NUMBER), session);
        store_text(c, text, KEY_MASK, self.at(MASK), 0x40)?;
        let connection = c.lw(self.at(CONNECTION));
        call_wide(c, PROTO_ARIES_UNCONNECT, [connection])?;
        if c.lw(self.at(PEER_ADDRESS)) == 0 {
            store_text(c, text, KEY_DOWN, self.at(DOWN_TEXT), 0x100)?;
            self.changed(c, SERVER_DOWN);
            return Ok(false);
        }
        self.set_state(c, b"conn");
        call_wide(c, LOBBY_API_PING_SERVER, [self.api])?;
        let peer = [PEER_ADDRESS, PEER_PORT].map(|field| c.lw(self.at(field)));
        let args = [self.api, sx(CONNECTING_FORMAT), peer[0], peer[1]];
        call_wide(c, LOBBY_API_DEBUG_PRINTF, args)?;
        let peer = [PEER_ADDRESS, PEER_PORT].map(|field| c.lw(self.at(field)));
        let connection = c.lw(self.at(CONNECTION));
        call_wide(c, PROTO_ARIES_CONNECT, [connection, peer[0], peer[1]])?;
        let own = c.lw(self.at(LOCAL_ADDRESS));
        let mut record = TagRecord::new(RECORD_SIZE);
        record.set_address(c, KEY_ADDR.into(), own)?;
        record.set_number(c, KEY_PORT.into(), port)?;
        self.send(c, b"addr", &record)?;
        Ok(true)
    }

    fn dispatch(self, c: &mut Cpu, kind: u32, code: u32, text: u32) -> R<()> {
        let kind = kind.to_be_bytes();
        match &kind {
            b"auth" if code == 0 => {
                self.set_state(c, &kind);
                self.changed(c, LOGGED_IN);
                store_text(c, text, KEY_NAME, self.at(ACCOUNT_NAME), 0x40)?;
                let own = address(c, text, KEY_ADDR);
                c.sw(self.at(OWN_ADDRESS), own);
            }
            b"acct" if code == 0 => {
                self.set_state(c, &kind);
                self.changed(c, LOGGED_IN);
            }
            b"snap" => {
                let due = (c.lw(self.at(SNAPSHOTS)) as u32).wrapping_sub(1);
                c.sw(self.at(SNAPSHOTS), sx(due));
                if due == 0 && code == 0 {
                    let list = number(c, text, KEY_CHAN, 0);
                    c.sw(self.at(SNAPSHOT_LIST), list);
                }
            }
            b"sele" if code == 0 => {
                let more = number(c, text, KEY_MORE, 0);
                c.sw(self.at(MORE), more);
                let slots = number(c, text, KEY_SLOTS, 0);
                c.sw(self.at(SLOTS), slots);
            }
            b"pers" if code == 0 => {
                store_text(c, text, KEY_PERS, self.at(PERSONA_NAME), 0x40)?;
                c.sw(self.at(NEXT_SERVER_PING), self.now);
            }
            b"+ses" => self.session(c, text)?,
            b"+msg" => self.message(c, text)?,
            b"+who" => self.own_record(c, text)?,
            b"+rom" => self.room(c, text)?,
            b"+pop" => self.room_counts(c, text)?,
            b"+usr" => self.user(c, text)?,
            b"+rnk" => self.rank(c, text)?,
            b"+snp" => self.snapshot(c, text)?,
            b"move" | b"room" => {
                if code == 0 {
                    let left = number(c, text, KEY_LIDENT, u64::MAX);
                    if left as i64 >= 0 {
                        let count = number(c, text, KEY_LCOUNT, 0);
                        self.update_room_count(c, left, count)?;
                    }
                }
                if &kind == b"move" {
                    const POP_HEAD: u32 = 0x003e_ada0;
                    let keys = [KEY_IDENT, KEY_COUNT, KEY_NAME, KEY_FLAGS];
                    self.enter_room(c, text, keys, POP_HEAD)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `+ses`: a race was set up.
    fn session(self, c: &mut Cpu, text: u32) -> R<()> {
        const SIZE: u64 = 0x110;
        const TEXTS: [(u32, u32, i64); 9] = [
            (KEY_NAME, 0x00, 0x20),
            (KEY_SELF, 0x20, 0x20),
            (KEY_HOST, 0x40, 0x20),
            (KEY_OPPO, 0x60, 0x20),
            (KEY_P1, 0x80, 0x10),
            (KEY_P2, 0x90, 0x10),
            (KEY_P3, 0xa0, 0x10),
            (KEY_P4, 0xb0, 0x10),
            (KEY_AUTH, 0xd0, 0x40),
        ];
        const ADDRESSES: [(u32, u32); 2] = [(KEY_ADDR, 0xc0), (KEY_FROM, 0xc4)];
        const SEED: u32 = 0xc8;
        const WHEN: u32 = 0xcc;
        let session = self.at(SESSION);
        call_wide(c, MEMSET, [sx(session), 0, SIZE])?;
        for (key, offset, size) in TEXTS {
            store_text(c, text, key, session.wrapping_add(offset), size)?;
        }
        for (key, offset) in ADDRESSES {
            let value = address(c, text, key);
            c.sw(session.wrapping_add(offset), value);
        }
        let seed = number(c, text, KEY_SEED, 0);
        c.sw(session.wrapping_add(SEED), seed);
        let when = tag_field_find(c, text, KEY_WHEN);
        let when = tag_field_get_date(c, sx(when), 0)?;
        c.sw(session.wrapping_add(WHEN), when);
        self.changed(c, PLAY_CHANGED);
        self.notify(c, PLAY_CALLBACK, [4, tag(b"play"), 0, text])
    }

    /// `+msg`: a chat message.
    fn message(self, c: &mut Cpu, text: u32) -> R<()> {
        const PRIVATE: u32 = 0x10000;
        const BROADCAST: u32 = 0x4;
        if c.lw(self.at(MESSAGE_CALLBACK)) == 0 {
            return Ok(());
        }
        let flags = flags(c, text, KEY_F, 0) as u32;
        let kind = if flags & PRIVATE != 0 {
            b"priv"
        } else if flags & BROADCAST != 0 {
            b"cast"
        } else {
            b"chat"
        };
        self.notify(c, MESSAGE_CALLBACK, [1, tag(kind), flags, text])
    }

    /// `+who`: the player's own record.
    fn own_record(self, c: &mut Cpu, text: u32) -> R<()> {
        const POP_HEAD: u32 = 0x003e_a078;
        store_text(c, text, KEY_N, self.at(PERSONA_NAME), 0x40)?;
        let own = flags(c, text, KEY_F, 0);
        c.sw(self.at(OWN_FLAGS), own);
        self.enter_room(c, text, [KEY_RI, KEY_RT, KEY_R, KEY_RF], POP_HEAD)
    }

    /// The player is in the room with this number, count, name and flags. In a new one, no other
    /// player is known yet.
    fn enter_room(self, c: &mut Cpu, text: u32, keys: [u32; 4], head: u32) -> R<()> {
        let [ident, count, name, room_flags] = keys;
        let room = number(c, text, ident, 0);
        let count = number(c, text, count, 0);
        if room == c.lw(self.at(ROOM)) {
            return Ok(());
        }
        c.sw(self.at(ROOM), room);
        self.update_room_count(c, room, count)?;
        store_text(c, text, name, self.at(ROOM_NAME), 0x40)?;
        let room_flags = flags(c, text, room_flags, 0);
        c.sw(self.at(ROOM_FLAGS), room_flags);
        self.changed(c, ROOM_CHANGED);
        if c.lw(self.at(USER_LIST)) != 0 {
            clear_list(c, self.at(USER_LIST), head)?;
            self.changed(c, USERS_CHANGED);
        }
        Ok(())
    }

    /// The hash and the list at `list`.
    fn list(self, c: &mut Cpu, list: u32) -> [u64; 2] {
        [list, list + 4].map(|field| c.lw(self.at(field)))
    }

    /// Take the entry `number` out of the list at `list`, if it is there.
    fn remove(self, c: &mut Cpu, list: u32, number: u64) -> R<()> {
        let [hash, _] = self.list(c, list);
        let node = call_wide(c, LOBBY_HASH_FIND_INT, [hash, number])?;
        if node != 0 {
            let [hash, _] = self.list(c, list);
            call_wide(c, LOBBY_HASH_DEL_INT, [hash, number])?;
            let [_, entries] = self.list(c, list);
            let data = call_wide(c, LOBBY_LIST_REMOVE, [entries, node])?;
            call_wide(c, LOBBY_MEM_FREE, [data])?;
        }
        Ok(())
    }

    /// `+rom`: a room, or without a name the number of one that is gone.
    fn room(self, c: &mut Cpu, text: u32) -> R<()> {
        const SIZE: u32 = 0x68;
        const PASSWORD: u64 = 0x10000;
        const FLAGS: u32 = 0x08;
        const LIMIT: u32 = 0x0c;
        const OPEN: u32 = 0x18;
        const NAME: u32 = 0x1c;
        const HOST_NAME: u32 = 0x3c;
        const PING: u32 = 0x5c;
        const HOST_ADDRESS: u32 = 0x64;
        const UNKNOWN_PING: u32 = 0x004a_4a18; // "---"
        if c.lw(self.at(ROOM_LIST)) == 0 {
            return Ok(());
        }
        let ident = number(c, text, KEY_I, u64::MAX);
        if (ident as i64) < 0 {
            return Ok(());
        }
        if tag_field_find(c, text, KEY_N) == 0 {
            self.remove(c, ROOM_LIST, ident)?;
            self.changed(c, ROOMS_CHANGED);
            return Ok(());
        }
        let room = call_wide(c, LOBBY_MEM_ALLOC, [SIZE.into()])?;
        call_wide(c, MEMSET, [room, 0, SIZE.into()])?;
        let at = |offset: u32| (room as u32).wrapping_add(offset);
        c.sw(at(0), ident);
        store_text(c, text, KEY_N, at(NAME), 0x20)?;
        store_text(c, text, KEY_H, at(HOST_NAME), 0x20)?;
        let room_flags = flags(c, text, KEY_F, u64::MAX);
        c.sw(at(FLAGS), room_flags);
        let host = address(c, text, KEY_A);
        c.sw(at(HOST_ADDRESS), host);
        let count = number(c, text, KEY_T, 0);
        let limit = number(c, text, KEY_L, 0);
        c.sw(at(LIMIT), limit);
        set_room_count(c, room as u32, count as i32);
        let open: &[u8] = if room_flags & PASSWORD != 0 {
            b"No"
        } else {
            b"Yes"
        };
        write_text(c, at(OPEN), open);
        let ping = number(c, text, KEY_P, u64::MAX) as i32;
        if ping == 0 {
            let unknown = c.lw(UNKNOWN_PING);
            c.sw(at(PING), unknown);
        } else if ping > 0 {
            set_ping_text(c, at(PING), format!("~{ping}ms").as_bytes());
        }

        let [hash, _] = self.list(c, ROOM_LIST);
        let ident = c.lw(at(0));
        let node = call_wide(c, LOBBY_HASH_FIND_INT, [hash, ident])?;
        let [_, entries] = self.list(c, ROOM_LIST);
        if node == 0 {
            let node = call_wide(c, LOBBY_LIST_ADD, [entries, room])?;
            let ident = c.lw(at(0));
            let [hash, _] = self.list(c, ROOM_LIST);
            call_wide(c, LOBBY_HASH_ADD_INT, [hash, ident, node])?;
        } else {
            let old = call_wide(c, LOBBY_LIST_GET_DATA, [entries, node])?;
            if old != 0 {
                // A time that we measured ourselves is better than the server's.
                let shown = guest_text(c, (old as u32).wrapping_add(PING));
                if shown.first().is_some_and(u8::is_ascii_digit) {
                    set_ping_text(c, at(PING), &shown);
                }
            }
            call_wide(c, LOBBY_MEM_FREE, [old])?;
            let [_, entries] = self.list(c, ROOM_LIST);
            call_wide(c, LOBBY_LIST_UPDATE, [entries, node, room])?;
        }
        self.changed(c, ROOMS_CHANGED);
        Ok(())
    }

    /// `+pop`: how many players rooms have, as `room:count` pairs.
    fn room_counts(self, c: &mut Cpu, text: u32) -> R<()> {
        const TEXT_SIZE: i64 = 0x200;
        const PAIR_HEAD: u32 = 0x003e_a3b0;
        const ROOM_HEAD: u32 = 0x003e_a3c8;
        const COUNT_HEAD: u32 = 0x003e_a418;
        fn digits(c: &mut Cpu, pairs: &mut &[u8], head: u32) -> u64 {
            let mut number = 0u32;
            while let [digit @ b'0'..=b'9', rest @ ..] = *pairs {
                let digit = u32::from(digit & 0xf);
                number = number.wrapping_mul(10).wrapping_add(digit);
                *pairs = rest;
                if rest.first().is_some_and(u8::is_ascii_digit) {
                    poll(c, head);
                }
            }
            sx(number)
        }
        if c.lw(self.at(ROOM_LIST)) == 0 {
            return Ok(());
        }
        let field = tag_field_find(c, text, KEY_Z);
        let pairs = string_value(c, field, TEXT_SIZE, NO_TEXT);
        let mut pairs = pairs.text();
        while !pairs.is_empty() {
            let room = digits(c, &mut pairs, ROOM_HEAD);
            if room == 0 {
                break;
            }
            pairs = pairs.get(1..).unwrap_or_default();
            // The count of the player's own room comes with other packets.
            let own = c.lw(self.at(ROOM));
            let count = digits(c, &mut pairs, COUNT_HEAD);
            pairs = pairs.get(1..).unwrap_or_default();
            if room != own {
                self.update_room_count(c, room, count)?;
            }
            if !pairs.is_empty() {
                poll(c, PAIR_HEAD);
            }
        }
        Ok(())
    }

    /// `+usr`: a player in the room, or without a name the number of one who left.
    fn user(self, c: &mut Cpu, text: u32) -> R<()> {
        const SIZE: u32 = 0x138;
        const SELF: u64 = 0x20_0000;
        const COPY_HEADS: [u32; 2] = [0x003e_a66c, 0x003e_a610];
        if c.lw(self.at(USER_LIST)) == 0 {
            return Ok(());
        }
        let ident = number(c, text, KEY_I, u64::MAX);
        if (ident as i64) < 0 {
            return Ok(());
        }
        if tag_field_find(c, text, KEY_N) == 0 {
            self.remove(c, USER_LIST, ident)?;
        } else {
            let user = call_wide(c, LOBBY_MEM_ALLOC, [SIZE.into()])?;
            call_wide(c, MEMSET, [user, 0, SIZE.into()])?;
            let at = |offset: u32| (user as u32).wrapping_add(offset);
            c.sw(at(0), ident);
            store_text(c, text, KEY_N, at(0x8), 0x20)?;
            let from = address(c, text, KEY_A);
            c.sw(at(0x30), from);
            store_text(c, text, KEY_P, at(0x28), 8)?;
            let user_flags = flags(c, text, KEY_F, 0);
            c.sw(at(4), user_flags);
            store_text(c, text, KEY_S, at(0x38), 0x80)?;
            let rank = number(c, text, KEY_R, 0);
            c.sw(at(0x34), rank);
            store_text(c, text, KEY_X, at(0xb8), 0x80)?;

            let [hash, _] = self.list(c, USER_LIST);
            let ident = c.lw(at(0));
            let node = call_wide(c, LOBBY_HASH_FIND_INT, [hash, ident])?;
            let entry = if node == 0 {
                let [_, entries] = self.list(c, USER_LIST);
                let node = call_wide(c, LOBBY_LIST_ADD, [entries, user])?;
                let [hash, _] = self.list(c, USER_LIST);
                let ident = c.lw(at(0));
                call_wide(c, LOBBY_HASH_ADD_INT, [hash, ident, node])?;
                user
            } else {
                let old = self.replace(c, USER_LIST, node, user, SIZE, COPY_HEADS)?;
                call_wide(c, LOBBY_MEM_FREE, [user])?;
                old
            };
            let user_flags = c.lw((entry as u32).wrapping_add(4));
            if user_flags & SELF != 0 {
                c.sw(self.at(OWN_FLAGS), user_flags);
            }
        }
        let count = number(c, text, KEY_T, 0);
        let room = c.lw(self.at(ROOM));
        self.update_room_count(c, room, count)?;
        self.changed(c, USERS_CHANGED);
        Ok(())
    }

    /// Copy the entry at `from` over the one at `node`, and return where that is.
    fn replace(
        self,
        c: &mut Cpu,
        list: u32,
        node: u64,
        from: u64,
        size: u32,
        heads: [u32; 2],
    ) -> R<u64> {
        let [_, entries] = self.list(c, list);
        let old = call_wide(c, LOBBY_LIST_GET_DATA, [entries, node])?;
        let [aligned, unaligned] = heads;
        let head = if (from | old) & 7 == 0 {
            aligned
        } else {
            unaligned
        };
        let bytes = read_record(c, from as u32, size, head);
        for (byte, at) in bytes.into_iter().zip(old as u32..) {
            c.sb(at, byte.into());
        }
        let [_, entries] = self.list(c, list);
        call_wide(c, LOBBY_LIST_UPDATE, [entries, node, old])?;
        Ok(old)
    }

    /// A line of a ranking. The original does not clear it, and the bytes behind the texts are
    /// those of the last block in this place.
    fn rank_line(self, c: &mut Cpu, text: u32, keys: [u32; 2]) -> R<u64> {
        const MAX_RANK: i64 = 0x1fff;
        let [rank, extra] = keys;
        let line = call_wide(c, LOBBY_MEM_ALLOC, [RANK_SIZE.into()])?;
        let at = |offset: u32| (line as u32).wrapping_add(offset);
        let extra = if extra == 0 {
            0
        } else {
            number(c, text, extra, 0)
        };
        c.sw(at(4), extra);
        let rank = number(c, text, rank, 0);
        c.sw(at(0), rank);
        store_text(c, text, KEY_N, at(RANK_NAME), 0x20)?;
        store_text(c, text, KEY_S, at(0x28), 0x80)?;
        if c.lw(at(0)) as i64 > MAX_RANK {
            c.sw(at(0), MAX_RANK as u64);
        }
        Ok(line)
    }

    /// Put `line` at the end of the list at `list`.
    fn add_line(self, c: &mut Cpu, list: u32, line: u64) -> R<()> {
        let [_, entries] = self.list(c, list);
        let node = call_wide(c, LOBBY_LIST_ADD, [entries, line])?;
        let [hash, _] = self.list(c, list);
        let name = sx((line as u32).wrapping_add(RANK_NAME));
        call_wide(c, LOBBY_HASH_ADD_STR, [hash, name, node])?;
        Ok(())
    }

    /// `+rnk`: a line of the ranking, one without a rank that is gone, or the end of all.
    fn rank(self, c: &mut Cpu, text: u32) -> R<()> {
        const POP_HEAD: u32 = 0x003e_a7d8;
        const COPY_HEADS: [u32; 2] = [0x003e_a96c, 0x003e_a914];
        const CLEAR: u64 = -2i64 as u64;
        if c.lw(self.at(RANK_LIST)) == 0 {
            return Ok(());
        }
        if number(c, text, KEY_D, 0) == CLEAR {
            clear_list(c, self.at(RANK_LIST), POP_HEAD)?;
            self.changed(c, RANKS_CHANGED);
            return Ok(());
        }
        let line = self.rank_line(c, text, [KEY_A, 0])?;
        let name = sx((line as u32).wrapping_add(RANK_NAME));
        let [hash, _] = self.list(c, RANK_LIST);
        let node = call_wide(c, LOBBY_HASH_FIND_STR, [hash, name])?;
        let ranked = c.lw(line as u32) as i64 > 0;
        if node == 0 && ranked {
            self.add_line(c, RANK_LIST, line)?;
        } else {
            if node != 0 && ranked {
                self.replace(c, RANK_LIST, node, line, RANK_SIZE, COPY_HEADS)?;
            } else if node != 0 {
                let [hash, _] = self.list(c, RANK_LIST);
                let node = call_wide(c, LOBBY_HASH_DEL_STR, [hash, name])?;
                let [_, entries] = self.list(c, RANK_LIST);
                let data = call_wide(c, LOBBY_LIST_REMOVE, [entries, node])?;
                call_wide(c, LOBBY_MEM_FREE, [data])?;
            }
            call_wide(c, LOBBY_MEM_FREE, [line])?;
        }
        self.changed(c, RANKS_CHANGED);
        Ok(())
    }

    /// `+snp`: a line of the part of a ranking that a `snap` packet asked for.
    fn snapshot(self, c: &mut Cpu, text: u32) -> R<()> {
        const COPY_HEADS: [u32; 2] = [0x003e_abe4, 0x003e_ab8c];
        let number = c.lw(self.at(SNAPSHOT_LIST)) as u32;
        let list = ROOM_LIST.wrapping_add(LIST_SIZE.wrapping_mul(number));
        if !SNAPSHOT_LISTS.contains(&number) || c.lw(self.at(list)) == 0 {
            return Ok(());
        }
        let line = self.rank_line(c, text, [KEY_P, KEY_R])?;
        let name = sx((line as u32).wrapping_add(RANK_NAME));
        let [hash, _] = self.list(c, list);
        let node = call_wide(c, LOBBY_HASH_FIND_STR, [hash, name])?;
        if node == 0 {
            self.add_line(c, list, line)?;
        } else {
            self.replace(c, list, node, line, RANK_SIZE, COPY_HEADS)?;
            call_wide(c, LOBBY_MEM_FREE, [line])?;
        }
        self.changed(c, RANKS_CHANGED);
        Ok(())
    }
}

/// A line of a ranking: the rank, a number, the name and a text.
const RANK_SIZE: u32 = 0xa8;
const RANK_NAME: u32 = 0x8;

/// The `size` bytes at `at`. The original copies them in blocks and polls between two of these.
pub(crate) fn read_record(c: &mut Cpu, at: u32, size: u32, head: u32) -> Vec<u8> {
    const BLOCK: u32 = 0x20;
    let blocks = size / BLOCK;
    let mut bytes = Vec::new();
    for offset in 0..size {
        if offset % BLOCK == 0 && (1..blocks).contains(&(offset / BLOCK)) {
            poll(c, head);
        }
        bytes.push(c.lbu(at.wrapping_add(offset)) as u8);
    }
    bytes
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_lobby_api_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = lobby_api_update(c, arg64(c, 0)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x003e_95c8, a_lobby_api_update, "LobbyApi_Update")];

#[cfg(test)]
mod update_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::lobby_fakes::{CONNECTED, PACKET_CALLBACK, *};
    use crate::ssx3_ee::s14;

    const API: u32 = LOBBY;
    const NOW: u32 = 0x10_0000;
    const NODE: u32 = 0x2222_0000;
    /// An entry that a list has already, at an even and at an odd place.
    const ENTRIES: [u32; 2] = [OBJECT, OBJECT + 0x204];
    const OWN_ROOM: u32 = 40;
    const HEARD: [u32; 4] = [
        super::PACKET_CALLBACK,
        MESSAGE_CALLBACK,
        STATE_CALLBACK,
        PLAY_CALLBACK,
    ];

    /// Online, with every list and callback, no packets and nothing due.
    fn online(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
        let words = [
            (super::CONNECTION, r.next_u32() | 1),
            (CHANGES, 0x0120_0000),
            (STATE, tag(b"idle")),
            (DEADLINE, NOW + 100),
            (LAST_UPDATE, NOW - 16),
            (NEXT_SERVER_PING, 0),
            (SERVER_PING, u32::MAX),
            (OWN_FLAGS, 0),
            (ROOM, OWN_ROOM),
            (PEER_ADDRESS, 0x0102_0304),
            (PEER_PORT, 7),
            (SNAPSHOT_LIST, 5),
            (SNAPSHOTS, 1),
        ];
        put(c, API, &words);
        for list in 0..8 {
            let slot = ROOM_LIST + LIST_SIZE * list;
            put(
                c,
                API,
                &[
                    (slot, 0x3330_0000 + (list << 16)),
                    (slot + 4, 0x4440_0000 + (list << 16)),
                ],
            );
        }
        for callback in HEARD {
            put(
                c,
                API,
                &[(callback, CALLBACK), (callback + 4, r.next_u32())],
            );
        }
        s.always(TICK, NOW.into());
        s.effect(POP_REQUEST, |c, _| {
            let request = c.g[A1][0] as u32;
            put(c, request, &[(0x38, 0)]);
        });
        packets(c, s, &[]);
        args(c, &[pointer(r, API)]);
    }

    fn update(seeds: u32, fixture: Fixture, exits: Exits) -> Row {
        Row {
            entry: 0x003e_95c8,
            old: s14::f_003e95c8__generated,
            table: TYPED,
            seeds,
            fixture,
            exits,
        }
    }

    // --- Times and states. ---

    fn times(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        online(c, r, s);
        // Not updated yet, at the longest update, past it, long ago, and in the future.
        let last = [0, NOW - 5000, NOW - 5001, NOW - 90_000, NOW + 9, NOW - 1][seed as usize % 6];
        let deadline = [NOW, NOW - 1, NOW + 1, 0, NOW - 5001, NOW - 5002][seed as usize / 6 % 6];
        let states = [b"idle", b"offl", b"term", b"conn"];
        let next = [0, NOW, NOW + 1, NOW - 1, u32::MAX, 1][seed as usize % 6];
        let words = [
            (STATE, tag(states[(seed / 36 % 4) as usize])),
            (LAST_UPDATE, last),
            (DEADLINE, deadline),
            (NEXT_SERVER_PING, next),
        ];
        put(c, API, &words);
        if seed % 2 == 0 {
            s.effect(TERMINATE, |c, _| put(c, API, &[(STATE, tag(b"term"))]));
        }
        if seed / 36 == 4 {
            put(c, API, &[(super::CONNECTION, 0)]);
        }
        // A clock that has come round to negative numbers.
        if seed / 36 == 5 {
            s.always(TICK, sx(0x8000_0000 + NOW));
            let words = [
                (LAST_UPDATE, 0x8000_0000_u32.wrapping_add(last)),
                (DEADLINE, 0x8000_0000_u32.wrapping_add(deadline)),
                (NEXT_SERVER_PING, 0x8000_0000_u32.wrapping_add(next)),
            ];
            put(c, API, &words);
        }
    }

    #[test]
    fn lobby_api_update_keeps_time() {
        const WHOLE: &[u32] = &[TICK, PROCESS_PINGS, PEEK, SORT_LISTS];
        const PINGS: &[u32] = &[TICK, PROCESS_PINGS, PEEK, SORT_LISTS, PING_SERVER];
        check(update(
            216,
            times,
            &[
                (&[], None),
                (&[TICK], Some(0x6f66_666c)),
                (&[TICK], Some(0x7465_726d)),
                (&[TICK, TERMINATE], Some(0x7465_726d)),
                (WHOLE, Some(0)),
                (WHOLE, Some(1)),
                (PINGS, Some(NOW as u64 + 30_000)),
            ],
        ));
    }

    // --- Connecting, logging in, and pings. ---

    const BROKEN: u32 = super::BROKEN;
    const LOGIN: [&[Packet]; 33] = [
        &[
            (CONNECTED, u32::MAX, b""),
            (b"skey", 0, b"SKEY=$000102030405060708090a0b0c0d0e0f10"),
        ],
        &[(CONNECTED, u32::MAX, b""), (b"sele", 0, b"MORE=3 SLOTS=4")],
        &[
            (CONNECTED, u32::MAX, b""),
            (b"skey", 1, b"SKEY=$aa"),
            (b"sele", 1, b""),
        ],
        &[(CONNECTED, BROKEN, b"")],
        &[(b"NONE", BROKEN, b"")],
        &[(b"NONE", 0x6175_7468, b"")],
        &[(CONNECTED, 0x6175_7468, b"")],
        &[(b"auth", 0, b"NAME=mac ADDR=10.0.0.7")],
        &[(b"auth", 0, b"")],
        &[(b"auth", 9, b"NAME=mac")],
        &[(b"acct", 0, b"NAME=mac")],
        &[(b"acct", 2, b"")],
        &[(b"snap", 0, b"CHAN=6"), (b"snap", 0, b"CHAN=7")],
        &[(b"snap", 4, b"CHAN=6")],
        &[(b"snap", 0, b"")],
        &[(b"sele", 0, b"MORE=1 SLOTS=9")],
        &[(b"sele", 3, b"MORE=1 SLOTS=9")],
        &[(b"pers", 0, b"PERS=zoe")],
        &[(b"pers", 1, b"PERS=zoe")],
        &[(b"~png", 0, b"REF=1")],
        &[(b"~png", 8, b"TIME=5 REF=1"), (b"~png", 0, b"")],
        &[
            (b"@dir", 0, b"ADDR=1.2.3.4 PORT=10900 SESS=77 MASK=0123abcd"),
            (b"NONE", 0, b""),
        ],
        &[(b"@dir", 0, b"DIRECT=1 ADDR=1.2.3.4 PORT=10900 SESS=77")],
        &[(b"@dir", 0, b"DOWN=\"back at noon\""), (b"auth", 0, b"")],
        &[(b"auth", 0, b"NAME=mac"), (CONNECTED, u32::MAX, b"")],
        &[(b"@dir", 0, b"DIRECT=1 DOWN=x")],
        &[(b"skey", 0, b"SKEY=$aa")],
        &[(b"room", 0, b"LIDENT=5 LCOUNT=3 IDENT=8")],
        &[(b"room", 0, b""), (b"room", 1, b"LIDENT=5")],
        &[(b"NONE", 0, b"text")],
        &[(b"sele", 0, b"")],
        &[(b"room", 0, b"LIDENT=5")],
        &[(b"@dir", 0, b"ADDR=1.2.0.0 PORT=5")],
    ];

    fn login(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        online(c, r, s);
        crate::tags::data::lobby_data(c);
        packets(c, s, LOGIN[seed as usize % LOGIN.len()]);
        let variant = seed / LOGIN.len() as u32;
        let state = match variant {
            0 => b"idle",
            1 => b"rdir",
            2 => b"conn",
            3 => b"skey",
            4 => b"rdir",
            _ => b"auth",
        };
        put(c, API, &[(STATE, tag(state))]);
        if variant % 2 == 1 {
            // Nobody listens, but the last ping's time is known.
            HEARD
                .iter()
                .for_each(|callback| put(c, API, &[(*callback, 0)]));
            put(c, API, &[(SERVER_PING, [0, 123][seed as usize % 2])]);
        }
        if variant == 3 {
            put(c, API, &[(SNAPSHOTS, 0x1_0001)]);
        }
        if variant == 4 {
            // No server to stay with.
            put(c, API, &[(PEER_ADDRESS, 0), (PEER_PORT, 0)]);
        }
        if variant % 3 == 2 {
            // Someone waits for this answer.
            s.effect(POP_REQUEST, |c, time| {
                let request = c.g[A1][0] as u32;
                put(c, request, &[(0x38, CALLBACK), (0x3c, 0x55aa_0077 + time)]);
            });
        }
        s.answers(STATUS, &[3658, sx(0xc0a8_0102)]);
        if variant == 5 {
            // Terminate as it is, seen by the packet after it.
            s.effect(TERMINATE, |c, _| put(c, API, &[(STATE, tag(b"term"))]));
        }
    }

    #[test]
    fn lobby_api_update_logs_in() {
        const MOVED: &[u32] = &[
            TICK,
            PROCESS_PINGS,
            PEEK,
            POP_REQUEST,
            STATUS,
            STATUS,
            UNCONNECT,
            PING_SERVER,
            PRINT,
            CONNECT,
            SEND,
            SORT_LISTS,
        ];
        check(update(
            198,
            login,
            &[
                (MOVED, Some(0)),
                (
                    &[TICK, PROCESS_PINGS, PEEK, SEND, RECEIVE, PEEK, SORT_LISTS],
                    Some(0),
                ),
            ],
        ));
    }

    /// The answer to a ping, with and without room for the time.
    #[test]
    fn lobby_api_update_answers_long_pings() {
        fn long(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            online(c, r, s);
            let time = [123_456, 0xffff][seed as usize / 7];
            put(c, API, &[(SERVER_PING, time)]);
            let body = letters([0xe0, 0xf0, 0xf5, 0xfe, 0xff, 0x100, 0x180][seed as usize % 7]);
            packets(c, s, &[(b"~png", seed, &body)]);
        }
        check(update(14, long, &[]));
    }

    // --- Rooms, players, rankings and races. ---

    const NEWS: [&[Packet]; 55] = [
        &[(b"+ses", 0, b"NAME=game SELF=mac HOST=zoe OPPO=kaori P1=a P2=b P3=c P4=d AUTH=xyz ADDR=1.2.3.4 FROM=5.6.7.8 SEED=99 WHEN=\"2003.10.21 13:05:09\"")],
        &[(b"+ses", 0, b"P1=seventeen-letters P2=0123456789abcdefgh SELF=a-name-of-more-than-thirty-one-letters")],
        &[(b"+ses", 0, b"")],
        &[(b"+msg", 0, b"F=A T=hello"), (b"+msg", 0, b"F=B"), (b"+msg", 0, b"F=C")],
        &[(b"+msg", 0, b"F=P"), (b"+msg", 0, b"F=Q"), (b"+msg", 0, b"F=R"), (b"+msg", 0, b"F=CQ")],
        &[(b"+msg", 0, b"T=hello"), (b"+msg", 0, b"F=ABCDEFGHIJKLMNOPQRSTUVWXYZ")],
        &[(b"+who", 0, b"N=mac F=AB RI=41 RT=12 R=lodge RF=C")],
        &[(b"+who", 0, b"N=mac F=U RI=40 RT=12 R=lodge RF=C")],
        &[(b"+who", 0, b"")],
        &[(b"+rom", 0, b"I=3 N=lodge H=zoe F=A A=1.2.3.4 T=7 L=50 P=80")],
        &[(b"+rom", 0, b"I=3 N=lodge F=Q T=999 P=0")],
        &[(b"+rom", 0, b"I=3 N=\"a room name of more than thirty-one letters\" H=\"a host name of more than thirty-one letters\"")],
        &[(b"+rom", 0, b"I=0 N=lodge F=AP T=-99 P=-1")],
        &[(b"+rom", 0, b"I=3")],
        &[(b"+rom", 0, b"N=lodge")],
        &[(b"+rom", 0, b"I=-1 N=lodge")],
        &[(b"+rom", 0, b"I=70000 N=\"\" P=9999")],
        &[(b"+pop", 0, b"Z=12:3/40:5/13:0/14:12")],
        &[(b"+pop", 0, b"Z=12:3/0:1/13:4")],
        &[(b"+pop", 0, b"Z=12/13:4")],
        &[(b"+pop", 0, b"Z=12:3//13:4")],
        &[(b"+pop", 0, b"Z=70000:123/5000000000:9999999999/7")],
        &[(b"+pop", 0, b"Z=x12:3")],
        &[(b"+pop", 0, b"")],
        &[(b"+usr", 0, b"I=6 N=zoe A=1.2.3.4 P=90ms F=A S=stats R=55 X=extra T=8")],
        &[(b"+usr", 0, b"I=6 N=zoe F=V T=8"), (b"+usr", 0, b"I=7 N=mac F=ABV")],
        &[(b"+usr", 0, b"I=0 N=zoe P=nine-letters")],
        &[(b"+usr", 0, b"I=6 T=7")],
        &[(b"+usr", 0, b"N=zoe T=7")],
        &[(b"+usr", 0, b"I=-1 N=zoe T=7")],
        &[(b"+rnk", 0, b"A=5 N=zoe S=stats")],
        &[(b"+rnk", 0, b"A=0 N=zoe")],
        &[(b"+rnk", 0, b"A=-4 N=zoe")],
        &[(b"+rnk", 0, b"A=8191 N=zoe"), (b"+rnk", 0, b"A=8192 N=mac")],
        &[(b"+rnk", 0, b"D=-2")],
        &[(b"+rnk", 0, b"D=-1 A=1 N=\"\"")],
        &[(b"+snp", 0, b"P=4 R=17 N=zoe S=stats")],
        &[(b"+snp", 0, b"P=9000 N=zoe")],
        &[(b"+snp", 0, b"R=1"), (b"+snp", 0, b"P=0 R=70000 N=mac")],
        &[(b"move", 0, b"LIDENT=40 LCOUNT=2 IDENT=41 COUNT=6 NAME=lodge FLAGS=C")],
        &[(b"move", 0, b"IDENT=40 COUNT=6")],
        &[(b"move", 5, b"LIDENT=40 IDENT=41 COUNT=6 NAME=lodge")],
        &[(b"move", 0, b"LIDENT=0 LCOUNT=1")],
        &[(b"room", 0, b"LIDENT=-1 IDENT=41")],
        &[(b"+usr", 3, b"I=6 N=zoe"), (b"+rom", 3, b"I=6")],
        &[(b"+xyz", 0, b"I=6 N=zoe")],
        &[(b"+usr", 0, b"I=70000 N=\"a rider name of more than thirty-one letters\" R=70000")],
        &[(b"+rnk", 0, b"A=3 N=\"a rider name of more than thirty-one letters\"")],
        // Flags beside those that count, and the one for the player's own entry.
        &[(b"+msg", 0, b"F=D")],
        &[(b"+rom", 0, b"I=3 N=lodge F=@ P=1")],
        &[(b"+usr", 0, b"I=6 N=mac F=U T=8")],
        &[(b"+usr", 0, b"I=6 N=zoe F=@")],
        // Ranks whose lower halves say something else.
        &[(b"+rnk", 0, b"A=70000 N=zoe")],
        &[(b"+rnk", 0, b"A=-60000 N=zoe")],
        &[(b"+snp", 0, b"P=70000 N=zoe")],
    ];

    fn news(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        online(c, r, s);
        crate::tags::data::lobby_data(c);
        packets(c, s, NEWS[seed as usize % NEWS.len()]);
        let variant = seed / NEWS.len() as u32;
        // Whether the lists have the entry already, and where.
        let node = if variant % 2 == 0 { 0 } else { sx(NODE) };
        s.always(HASH_FIND, node);
        s.always(HASH_FIND_NAME, node);
        let old = ENTRIES[(variant / 2 % 2) as usize];
        // The time that the old room shows: our own, the server's, or none.
        let shown: [&[u8]; 3] = [b"85ms", b"~70ms", b""];
        put_text(c, old + 0x5c, shown[(seed % 3) as usize]);
        s.always(LIST_DATA, sx(old));
        s.answers(HASH_POP, &[rand64(r) | 1, rand64(r) | 1, 0]);
        let list = [5, 4, 7, 0x1_0005, 3, 8, 0, 5][(variant % 8) as usize];
        put(c, API, &[(SNAPSHOT_LIST, list)]);
        match variant {
            // No lists.
            6 => (0..8).for_each(|list| put(c, API, &[(ROOM_LIST + LIST_SIZE * list, 0)])),
            7 => {
                // Nobody listens, and an old room has no data.
                HEARD
                    .iter()
                    .for_each(|callback| put(c, API, &[(*callback, 0)]));
                let kind = NEWS[seed as usize % NEWS.len()][0].0;
                if kind == b"+rom" {
                    s.always(LIST_DATA, 0);
                }
                let list = ROOM_LIST + LIST_SIZE * 5;
                put(c, API, &[(list, 0)]);
            }
            _ => {}
        }
        if variant == 2 {
            put(c, API, &[(ROOM, 0x1_0000 + OWN_ROOM)]);
        }
        if variant == 3 {
            // Places for new entries that are not at an even place either.
            s.always(MEM_ALLOC, sx(NEW + 4));
        }
    }

    #[test]
    fn lobby_api_update_takes_news() {
        const HEAD: [u32; 4] = [TICK, PROCESS_PINGS, PEEK, CALLBACK];
        check(update(
            440,
            news,
            &[
                (
                    &[
                        HEAD[0],
                        HEAD[1],
                        HEAD[2],
                        HEAD[3],
                        POP_REQUEST,
                        MEM_ALLOC,
                        CLEAR,
                        HASH_FIND,
                        LIST_ADD,
                        HASH_ADD,
                        RECEIVE,
                        PEEK,
                        SORT_LISTS,
                    ],
                    Some(0),
                ),
                (
                    &[
                        TICK,
                        PROCESS_PINGS,
                        PEEK,
                        CALLBACK,
                        POP_REQUEST,
                        HASH_FIND,
                        HASH_DELETE,
                        LIST_REMOVE,
                        MEM_FREE,
                        RECEIVE,
                        PEEK,
                        SORT_LISTS,
                    ],
                    Some(0),
                ),
                (
                    &[
                        TICK,
                        PROCESS_PINGS,
                        PEEK,
                        CALLBACK,
                        POP_REQUEST,
                        MEM_ALLOC,
                        HASH_FIND_NAME,
                        HASH_DELETE_NAME,
                        LIST_REMOVE,
                        MEM_FREE,
                        MEM_FREE,
                        RECEIVE,
                        PEEK,
                        SORT_LISTS,
                    ],
                    Some(0),
                ),
            ],
        ));
    }

    /// Callbacks that change the connection and the state: both are read again after each.
    #[test]
    fn lobby_api_update_sees_changes() {
        const REDIRECT: Packet = (b"@dir", 0, b"ADDR=1.2.3.4 PORT=10900 SESS=77 MASK=01");
        const MESSAGE: Packet = (b"+msg", 0, b"F=A T=hello");
        // The packets, and the state before and after the change.
        const CASES: [(&[Packet], &[u8; 4], &[u8; 4]); 6] = [
            (&[REDIRECT, MESSAGE], b"idle", b"rdir"),
            (&[REDIRECT, MESSAGE], b"rdir", b"idle"),
            (&[(b"skey", 0, b"SKEY=$aa"), MESSAGE], b"idle", b"skey"),
            (&[(b"skey", 0, b"SKEY=$aa"), MESSAGE], b"skey", b"idle"),
            (&[(CONNECTED, BROKEN, b""), MESSAGE], b"idle", b"conn"),
            (
                &[(b"~png", 0, b"REF=1"), (CONNECTED, BROKEN, b"")],
                b"conn",
                b"idle",
            ),
        ];
        fn changes(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            online(c, r, s);
            let (sent, before, after) = CASES[seed as usize % CASES.len()];
            packets(c, s, sent);
            let words = [
                (STATE, tag(before)),
                (super::PACKET_CALLBACK, PACKET_CALLBACK),
                (MESSAGE_CALLBACK, EVEN_CALLBACK),
            ];
            put(c, API, &words);
            let change = move |c: &mut Cpu, time| {
                let connection = (super::CONNECTION, 0x5550_0000 + time);
                put(c, API, &[connection, (STATE, tag(after))]);
            };
            match seed / CASES.len() as u32 {
                0 => s.effect(PACKET_CALLBACK, change),
                1 => {
                    // The callback of the request that this answers.
                    s.effect(POP_REQUEST, |c, _| {
                        let request = c.g[A1][0] as u32;
                        put(c, request, &[(0x38, CALLBACK), (0x3c, 0x55aa_0077)]);
                    });
                    s.effect(CALLBACK, change);
                }
                2 => s.effect(PROCESS_PINGS, change),
                _ => s.effect(TERMINATE, change),
            }
        }
        check(update(CASES.len() as u32 * 4, changes, &[]));
    }

    /// Every text that is stored, longer than its place.
    #[test]
    fn lobby_api_update_cuts_long_texts() {
        const LONG: [(&[u8; 4], &str); 10] = [
            (b"auth", "NAME"),
            (b"@dir", "MASK DOWN"),
            (b"pers", "PERS"),
            (b"+ses", "NAME SELF HOST OPPO P1 P2 P3 P4 AUTH"),
            (b"+who", "N R"),
            (b"move", "NAME"),
            (b"+rom", "I=3 N H"),
            (b"+usr", "I=6 N P S X"),
            (b"+rnk", "A=5 N S"),
            (b"+snp", "P=5 N S"),
        ];
        fn long(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            online(c, r, s);
            s.answers(HASH_POP, &[rand64(r) | 1, 0]);
            let Some(&(kind, keys)) = LONG.get(seed as usize) else {
                let pairs = ["Z=", &"12:3/".repeat(0x80)].concat();
                return packets(c, s, &[(b"+pop", 0, pairs.as_bytes())]);
            };
            if kind == b"@dir" {
                put(c, API, &[(STATE, tag(b"rdir"))]);
            }
            // Nine texts of the full length would take too many steps to search.
            let length = if kind == b"+ses" { 0x60 } else { 0x120 };
            let mut body = Vec::new();
            for key in keys.split(' ') {
                body.extend(key.bytes());
                if !key.contains('=') {
                    body.push(b'=');
                    body.extend(letters(length));
                }
                body.push(b' ');
            }
            packets(c, s, &[(kind, 0, &body)]);
        }
        check(update(LONG.len() as u32 + 1, long, &[]));
    }

    /// Counts and times that are too long for their texts, and what the room has behind them.
    #[test]
    fn lobby_api_update_limits_room_texts() {
        const ROOMS: [(&[u8], &[u8], &[u8]); 4] = [
            (b"I=3 N=lodge T=1000 A=1.2.3.4 P=10000", b"999", b"~10000m"),
            (
                b"I=3 N=lodge T=-2147483648 A=1.2.3.4 P=2147483647",
                b"-99",
                b"~214748",
            ),
            (
                b"I=3 N=lodge T=12345678 A=1.2.3.4 P=9999",
                b"999",
                b"~9999ms",
            ),
            // The old room's own time, which is as long as its text can be.
            (b"I=3 N=lodge T=-100 A=1.2.3.4 P=5", b"-99", b"1234567"),
        ];
        fn room(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            online(c, r, s);
            crate::tags::data::lobby_data(c);
            packets(c, s, &[(b"+rom", 0, ROOMS[seed as usize].0)]);
            s.always(HASH_FIND, if seed == 3 { sx(NODE) } else { 0 });
            put_text(c, OBJECT + 0x5c, b"123456789ms");
            s.always(LIST_DATA, sx(OBJECT));
        }
        for (seed, (_, count, ping)) in (0..).zip(ROOMS) {
            let (_, mut c) = alone(update(4, room, &[]), seed);
            assert_eq!(guest_text(&mut c, NEW + 0x14), count);
            assert_eq!(guest_text(&mut c, NEW + 0x18), b"No");
            assert_eq!(guest_text(&mut c, NEW + 0x1c), b"lodge");
            assert_eq!(guest_text(&mut c, NEW + 0x5c), ping);
            assert_eq!(c.bus.read32(NEW + 0x64), 0x0102_0304);
        }
    }
}

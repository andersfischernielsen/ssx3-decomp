//! The online library's IOP side, natively: the requests the game's DirtySock makes of
//! `DRTYSCKF.IRX` (and through it of the PS2 network stack), answered with host sockets.
//!
//! The game binds each request to a function by a pair of four-character codes (a service and
//! one of its functions, e.g. `sess`/`conn`), found in the table the IOP side hands over at
//! start-up ([`Net::table`]). A request carries two argument words, a block of data and room
//! for an answer; the answer is a status word and the bytes written ([`Net::call`]). Every
//! request is answered as it comes, without waiting on the network, except a TCP connect,
//! which waits for the connection (at most [`CONNECT_TIMEOUT`]).
//!
//! | service | functions | here |
//! | ------- | --------- | ---- |
//! | `netw` | create, destroy, start, shut down, status, list configurations | the interface is up once started; one broadband configuration on `mc0:` |
//! | `name` | look up, done, free, address | every name resolves to the configured server |
//! | `sess` | create, destroy, status, connect, disconnect, send, receive | a TCP connection to the configured server; receive hands over one lobby message at a time |
//! | `ping` | create, destroy, request, response | a request to the lobby's address is answered two polls later while a lobby connection is open (header, then the payload); no other address answers |
//! | `gmut`, `gmlk` | the race link and its set-up | UDP through the lobby's relay ([`link`]) |
//! | `http`, `mngl` | (web fetch, NAT traversal) | handles only; nothing behind them |
//!
//! The server is `SSX3_ONLINE=<host>:<port>`: the only address this crate ever dials. The port
//! stands in for the game's own lobby port; the ports the lobby then names are dialled as
//! given. Without the variable there is no service. The account it logs in with is generated
//! per run ([`Net::account_name`]); nothing is read from or written to the memory card.

mod delay;
mod level;
mod link;
mod packet;
mod reliable;
mod setup;

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A four-character code as the game holds it (first character in the high byte).
pub(crate) const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// The ids below this are not functions: 0 asks whether the service is on, 1 is the table,
/// 2 and 3 are the account the service logs in with (name, password; C strings), 4 is the
/// periodic work ([`Net::pump`]).
const FUNCTION_TABLE: u32 = 1;
const ACCOUNT_NAME: u32 = 2;
const ACCOUNT_PASSWORD: u32 = 3;
pub const PUMP: u32 = 4;

/// The account's password. The lobby this is for takes any (it keeps no accounts); the game
/// only needs one to be set.
const PASSWORD: &str = "anonymous";

/// What a quick-match join carries (`S3B`/`S3V`/`S3R` in the lobby message):
/// the build that is joining, the race-link protocol version, and the fixed
/// online rate. Online races simulate at 120 for every client (the rate is
/// switched at boot, see `ssx3_game_base::tick::install`), so the rate on the
/// wire is a check, not a negotiation.
pub const BUILD_ID: &str = env!("SSX3_NET_BUILD");
const PROTOCOL_VERSION_TEXT: &str = "1";
const ONLINE_RATE_TEXT: &str = "120";
const FIRST_FUNCTION: u32 = 0x100;

/// The functions `DRTYSCKF.IRX` registers, as (service, function); a function's id is
/// `FIRST_FUNCTION` plus its index.
const FUNCTIONS: &[(&[u8; 4], &[u8; 4])] = &[
    (b"netw", b"crea"),
    (b"netw", b"dest"),
    (b"netw", b"star"),
    (b"netw", b"shut"),
    (b"netw", b"stat"),
    (b"netw", b"list"),
    (b"http", b"crea"),
    (b"http", b"dest"),
    (b"http", b"get "),
    (b"http", b"info"),
    (b"http", b"data"),
    (b"sess", b"crea"),
    (b"sess", b"dest"),
    (b"sess", b"stat"),
    (b"sess", b"conn"),
    (b"sess", b"disc"),
    (b"sess", b"send"),
    (b"sess", b"recv"),
    (b"ping", b"crea"),
    (b"ping", b"dest"),
    (b"ping", b"requ"),
    (b"ping", b"resp"),
    (b"name", b"look"),
    (b"name", b"done"),
    (b"name", b"free"),
    (b"name", b"addr"),
    (b"mngl", b"crea"),
    (b"mngl", b"dest"),
    (b"mngl", b"conn"),
    (b"mngl", b"cmpl"),
    (b"gmlk", b"crea"),
    (b"gmlk", b"dest"),
    (b"gmlk", b"stat"),
    (b"gmlk", b"send"),
    (b"gmlk", b"recv"),
    (b"gmlk", b"ctrl"),
    (b"gmut", b"crea"),
    (b"gmut", b"dest"),
    (b"gmut", b"rset"),
    (b"gmut", b"conn"),
    (b"gmut", b"comp"),
    (b"gmut", b"stat"),
    (b"gmut", b"tabl"),
    (b"gmut", b"advt"),
    (b"gmut", b"with"),
    (b"gmut", b"loca"),
    (b"gmut", b"quer"),
];

/// The game's own lobby port; a connection to it goes to the configured port instead.
const STOCK_LOBBY_PORT: u16 = 11000;
/// How long a connect may take; the game waits on it, as on its own connect.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// A lobby message: `type[4] sub[4] size-be[4] body`, the size counting the header.
const MESSAGE_HEADER: usize = 12;
const MESSAGE_MAX: usize = 0x1_0000;
/// The most bytes held for one connection before reading stops (the socket holds the rest).
const HELD_MAX: usize = 0x4_0000;
/// One read of a lobby connection takes at most this much (a few lobby messages).
const READ_CHUNK: usize = 0x4000;
/// A full send buffer is waited out this many milliseconds before the connection is closed.
const SEND_WAITS: u32 = 10;
/// What the IOP side leaves in a connection's input once the connect has completed: one
/// header-only message of type and sub -1. The game answers it by sending its `skey`.
const CONNECTED_MESSAGE: [u8; MESSAGE_HEADER] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0x0c,
];
/// A network configuration entry (`netw`/`list`): its index (from 1), two names and its path.
const CONFIG_ENTRY: usize = 256;
const CONFIG_NAME: usize = 4;
const CONFIG_NAME2: usize = 66;
const CONFIG_PATH: usize = 128;
/// A locally administered address for `netw`/`stat` `macx`.
const MAC: [u8; 6] = [0x02, 0x0c, 0x29, 0x4f, 0x4e, 0x4c];
/// `sockaddr_in` as the IOP writes it: family (big-endian), port, address.
const SOCKADDR: usize = 16;
const AF_INET: u8 = 2;
/// A ping is answered on the second response poll after its request.
const PING_POLLS: u32 = 2;
/// A ping response starts with four words: the answering address, the time, the request's
/// sequence number and a spare. The game subtracts this size from the response's length before
/// it copies the payload, so a response is never shorter than it.
const PING_HEADER: usize = 16;

/// One request's answer: the status word, the bytes for the caller's output buffer, and
/// bytes to put elsewhere in the game's memory (the race link's status areas and records).
#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    pub status: u32,
    pub out: Vec<u8>,
    pub writes: Vec<link::Write>,
}

impl Answer {
    fn status(status: u32) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    fn out(out: Vec<u8>) -> Self {
        Self {
            out,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Session {
    stream: Option<TcpStream>,
    /// Bytes read from the socket and not yet handed over.
    held: Vec<u8>,
}

struct Ping {
    payload: Vec<u8>,
    polls: u32,
    target: Ipv4Addr,
    sequence: u32,
}

/// The network service.
pub struct Net {
    server: SocketAddrV4,
    trace: bool,
    started: bool,
    next_handle: u32,
    sessions: HashMap<u32, Session>,
    pings: HashMap<u32, Ping>,
    /// A random id for this run, added to the login messages (the lobby keys names on it).
    device: String,
    links: link::Links,
}

impl Net {
    /// The service for `SSX3_ONLINE=<host>:<port>` (`spec`), or `None` when the host does not
    /// resolve to an IPv4 address. The host may be an address or a name, on this machine, the
    /// local network or the internet; it is looked up once, here. IPv4 only: the game hands
    /// addresses around as `sockaddr_in`, and the lobby names its relay by an IPv4 address.
    /// `trace` logs every request that is not a poll.
    pub fn new(spec: &str, trace: bool) -> Option<Net> {
        let server = spec.to_socket_addrs().ok()?.find_map(|a| match a {
            SocketAddr::V4(v4) => Some(v4),
            SocketAddr::V6(_) => None,
        })?;
        Some(Net {
            server,
            trace,
            started: false,
            next_handle: 0,
            sessions: HashMap::new(),
            pings: HashMap::new(),
            device: random_hex(),
            links: link::Links::new(*server.ip(), trace),
        })
    }

    pub fn server(&self) -> SocketAddrV4 {
        self.server
    }

    /// Has the game started the network interface (`netw/star`)? From then on it runs
    /// against real time (the lobby's and the other player's).
    pub fn started(&self) -> bool {
        self.started
    }

    /// The periodic work (every VBlank, `vblank` long): the race links' traffic. Returns the
    /// bytes to put in the game's memory.
    pub fn pump(&mut self, vblank: Duration) -> Vec<link::Write> {
        self.links.pump(vblank)
    }

    /// How much longer the VBlank of the last [`Net::pump`] is to last, for the two games of a
    /// race to be level.
    pub fn hold_back(&self) -> Duration {
        self.links.hold_back
    }

    /// Send `wire` on connection `handle`; a connection that cannot take it is closed.
    fn send_on(&mut self, handle: u32, wire: &[u8]) -> bool {
        let Some(session) = self.sessions.get_mut(&handle) else {
            return false;
        };
        let sent = session.stream.as_mut().is_some_and(|s| send_all(s, wire));
        if !sent {
            session.stream = None;
        }
        sent
    }

    /// The account name of this run: generated from the device id, so two runs differ and
    /// nothing is kept on the memory card. The game's account names hold 16 characters.
    fn account_name(&self) -> String {
        format!("Rider{}", self.device[..6].to_ascii_uppercase())
    }

    /// The function table as the game reads it: 16-byte entries of index, service, function
    /// and the function's id, little-endian.
    fn table() -> Vec<u8> {
        let mut t = Vec::with_capacity(FUNCTIONS.len() * 16);
        for (i, (service, function)) in FUNCTIONS.iter().enumerate() {
            for w in [
                i as u32,
                fourcc(service),
                fourcc(function),
                FIRST_FUNCTION + i as u32,
            ] {
                t.extend_from_slice(&w.to_le_bytes());
            }
        }
        t
    }

    /// Answer request `id` (an id from the table) with its two argument words and data; at
    /// most `room` bytes of output.
    pub fn call(&mut self, id: u32, args: [u32; 2], data: &[u8], room: usize) -> Answer {
        if id == FUNCTION_TABLE {
            let table = Self::table();
            if room < table.len() {
                return Answer::default();
            }
            return Answer {
                status: FUNCTIONS.len() as u32,
                out: table,
                ..Answer::default()
            };
        }
        if id == ACCOUNT_NAME || id == ACCOUNT_PASSWORD {
            let mut out = if id == ACCOUNT_NAME {
                self.account_name().into_bytes()
            } else {
                PASSWORD.as_bytes().to_vec()
            };
            out.push(0);
            if room < out.len() {
                return Answer::default();
            }
            return Answer::out(out);
        }
        let Some((service, function)) = id
            .checked_sub(FIRST_FUNCTION)
            .and_then(|i| FUNCTIONS.get(i as usize))
        else {
            eprintln!("[net] unknown function id {id:#x}");
            return Answer::default();
        };
        let (answer, poll) = match (*service, *function) {
            (b"netw", f) => (self.network(f, args, data, room), f == b"stat"),
            (b"name", f) => (self.name(f, room), f == b"done"),
            (b"sess", f) => {
                let a = self.session(f, args, data, room);
                let quiet = match f {
                    b"recv" => a.out.is_empty(),
                    b"stat" => true,
                    _ => false,
                };
                (a, quiet)
            }
            (b"ping", f) => {
                let a = self.ping(f, args, data, room);
                let quiet = f == b"resp" && a.out.is_empty();
                (a, quiet)
            }
            (b"gmut", f) => {
                let a = self.connection(f, args);
                (a, f == b"comp")
            }
            (b"gmlk", f) => (self.packet_link(f, args, data, room), f != b"crea"),
            // A handle for each object; nothing behind it.
            (_, b"crea") => (Answer::status(self.handle()), false),
            _ => (Answer::default(), false),
        };
        if self.trace && !poll {
            eprintln!(
                "[net] {}/{} args {:#x} {:#x} data {} -> status {:#x} out {}{}",
                String::from_utf8_lossy(*service),
                String::from_utf8_lossy(*function),
                args[0],
                args[1],
                describe(data),
                answer.status,
                answer.out.len(),
                if answer.out.len() >= MESSAGE_HEADER && *function == b"recv" {
                    format!(" {}", describe(&answer.out))
                } else {
                    String::new()
                }
            );
        }
        answer
    }

    fn handle(&mut self) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }

    /// `netw`: the network interface. Status queries (`args[1]` names one) report an interface
    /// that is up from `star` to `shut`.
    fn network(&mut self, function: &[u8; 4], args: [u32; 2], data: &[u8], room: usize) -> Answer {
        match function {
            b"star" => self.started = true,
            b"shut" => self.started = false,
            b"stat" => {
                let up = self.started as u32;
                return match &args[1].to_be_bytes() {
                    b"host" => Answer::status(2 * up),
                    b"conn" | b"onln" => Answer::status(up),
                    b"addr" => Answer::status(up * u32::from(Ipv4Addr::LOCALHOST)),
                    b"macx" if room >= MAC.len() => Answer::out(MAC.to_vec()),
                    _ => Answer::default(),
                };
            }
            b"list" => {
                // One configuration, on the card in slot 1.
                if cstr(data) != b"mc0:" || room < CONFIG_ENTRY {
                    return Answer::default();
                }
                let mut entry = vec![0u8; CONFIG_ENTRY];
                entry[..4].copy_from_slice(&1u32.to_le_bytes());
                for (at, text) in [
                    (CONFIG_NAME, &b"Broadband"[..]),
                    (CONFIG_NAME2, b"Broadband"),
                    (CONFIG_PATH, b"mc0:Broadband#0"),
                ] {
                    entry[at..at + text.len()].copy_from_slice(text);
                }
                return Answer {
                    status: 1,
                    out: entry,
                    ..Answer::default()
                };
            }
            _ => {}
        }
        Answer::default()
    }

    /// `name`: host name lookups. Whatever the name, the answer is the configured server.
    fn name(&mut self, function: &[u8; 4], room: usize) -> Answer {
        match function {
            b"done" => Answer::status(1),
            b"addr" => {
                let address = u32::from(*self.server.ip());
                Answer {
                    status: address,
                    out: if room >= 4 {
                        address.to_le_bytes().to_vec()
                    } else {
                        Vec::new()
                    },
                    ..Answer::default()
                }
            }
            _ => Answer::default(),
        }
    }

    /// `sess`: lobby and buddy connections (TCP), by handle (`args[0]`).
    fn session(&mut self, function: &[u8; 4], args: [u32; 2], data: &[u8], room: usize) -> Answer {
        let handle = args[0];
        match function {
            b"crea" => {
                let h = self.handle();
                self.sessions.insert(h, Session::default());
                Answer::status(h)
            }
            b"dest" | b"disc" => {
                if function == b"dest" {
                    self.sessions.remove(&handle);
                } else if let Some(s) = self.sessions.get_mut(&handle) {
                    *s = Session::default();
                }
                Answer::default()
            }
            b"conn" => Answer::status(self.connect(handle, data) as u32),
            b"stat" => {
                // The peer's and our own address.
                if room < 2 * SOCKADDR {
                    return Answer::default();
                }
                let mut out = vec![0u8; 2 * SOCKADDR];
                if let Some(stream) = self.sessions.get(&handle).and_then(|s| s.stream.as_ref()) {
                    for (at, address) in [(0, stream.peer_addr()), (SOCKADDR, stream.local_addr())]
                    {
                        if let Ok(SocketAddr::V4(a)) = address {
                            out[at + 1] = AF_INET;
                            out[at + 2..at + 4].copy_from_slice(&a.port().to_be_bytes());
                            out[at + 4..at + 8].copy_from_slice(&a.ip().octets());
                        }
                    }
                }
                Answer::out(out)
            }
            b"send" => {
                let mut wire = with_device(data, &self.device);
                // A quick-match join says what it is: build, protocol
                // version and rate. The lobby refuses a join whose version
                // or rate is not its own, and pairs only equal builds,
                // before any race loads.
                if data.starts_with(b"quik") {
                    for (key, value) in [
                        ("S3B", BUILD_ID),
                        ("S3V", PROTOCOL_VERSION_TEXT),
                        ("S3R", ONLINE_RATE_TEXT),
                    ] {
                        if let Some(w) = add_field(&wire, key, value) {
                            wire = w;
                        }
                    }
                }
                let sent = self.send_on(handle, &wire);
                Answer::status(if sent { data.len() as u32 } else { 0 })
            }
            b"recv" => {
                let Some(session) = self.sessions.get_mut(&handle) else {
                    return Answer::default();
                };
                let Some(message) = session.receive(room) else {
                    return Answer::default();
                };
                if message.starts_with(b"quik") {
                    if let Some(reason) = field(&message, "S3NO") {
                        let reason: String = reason
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(16)
                            .collect();
                        eprintln!(
                            "[online] the lobby refused this join ({reason}); this build is {BUILD_ID}, protocol {PROTOCOL_VERSION_TEXT}, rate {ONLINE_RATE_TEXT} Hz"
                        );
                        return Answer::default();
                    }
                }
                // A session names the race link's relay route; one the game could not use, or
                // could read otherwise, is dropped before the game reads it.
                if message.starts_with(b"+ses") {
                    match setup::Session::parse(&message) {
                        Ok(session) => self.links.route = Some(session.route),
                        Err(why) => {
                            eprintln!("[online] the session is not usable ({why}): dropped");
                            return Answer::default();
                        }
                    }
                }
                Answer::out(message)
            }
            _ => Answer::default(),
        }
    }

    /// Connect session `handle` to the `sockaddr_in` in `data`. Only the configured server is
    /// ever dialled. Returns true on failure (the status the game expects).
    fn connect(&mut self, handle: u32, data: &[u8]) -> bool {
        if data.len() < 8 {
            return true;
        }
        let asked_port = u16::from_be_bytes([data[2], data[3]]);
        let asked = Ipv4Addr::new(data[4], data[5], data[6], data[7]);
        if asked != *self.server.ip() {
            eprintln!("[net] connect to {asked}:{asked_port} refused: not the SSX3_ONLINE server");
            return true;
        }
        let port = if asked_port == STOCK_LOBBY_PORT {
            self.server.port()
        } else {
            asked_port
        };
        let to = SocketAddr::V4(SocketAddrV4::new(asked, port));
        let stream = TcpStream::connect_timeout(&to, CONNECT_TIMEOUT).and_then(|s| {
            s.set_nonblocking(true)?;
            s.set_nodelay(true)?;
            Ok(s)
        });
        match stream {
            Ok(stream) => {
                if let Ok(SocketAddr::V4(local)) = stream.local_addr() {
                    self.links.local = *local.ip();
                }
                self.sessions.insert(
                    handle,
                    Session {
                        stream: Some(stream),
                        held: CONNECTED_MESSAGE.to_vec(),
                    },
                );
                false
            }
            Err(e) => {
                eprintln!("[net] connect to {to} failed: {e}");
                true
            }
        }
    }

    /// `gmut`: the connection to the other player (`args[0]` its handle, `args[1]` the mode
    /// on connect).
    fn connection(&mut self, function: &[u8; 4], args: [u32; 2]) -> Answer {
        match function {
            b"crea" => return Answer::status(self.handle()),
            b"conn" => self.links.connect(args[0], args[1]),
            b"comp" => return Answer::status(self.links.complete(args[0])),
            b"dest" => self.links.destroy(args[0]),
            _ => {}
        }
        Answer::default()
    }

    /// `gmlk`: the packet link (`args[0]` its handle; on create the connection's reference
    /// and `args[1]` the buffer size; on receive `args[1]` the record's address).
    fn packet_link(
        &mut self,
        function: &[u8; 4],
        args: [u32; 2],
        data: &[u8],
        room: usize,
    ) -> Answer {
        match function {
            b"crea" => {
                let h = self.handle();
                if !self.links.create(h, args[0], args[1], data) {
                    eprintln!(
                        "[net] race link: gmlk/crea on {:#x}, not a connection",
                        args[0]
                    );
                }
                Answer::status(h)
            }
            b"stat" if self.links.is_link(args[0]) && room >= link::STAT_BYTES => {
                Answer::out(self.links.stat(args[0]))
            }
            b"send" => {
                let (status, write) = self.links.send(args[0], data);
                Answer {
                    status,
                    writes: write.into_iter().collect(),
                    ..Answer::default()
                }
            }
            b"recv" => Answer {
                writes: self.links.arm(args[0], args[1]).into_iter().collect(),
                ..Answer::default()
            },
            b"dest" => {
                self.links.destroy(args[0]);
                Answer::default()
            }
            _ => Answer::default(),
        }
    }

    /// `ping`: a request's payload comes back as its response a couple of polls later.
    fn ping(&mut self, function: &[u8; 4], args: [u32; 2], data: &[u8], room: usize) -> Answer {
        let handle = args[0];
        match function {
            b"crea" => return Answer::status(self.handle()),
            b"dest" => {
                self.pings.remove(&handle);
            }
            b"requ" => {
                // The request's sequence number is its answer; the game matches the response
                // against it.
                let sequence = self.handle();
                self.pings.insert(
                    handle,
                    Ping {
                        payload: data.to_vec(),
                        polls: 0,
                        target: Ipv4Addr::from(args[1]),
                        sequence,
                    },
                );
                return Answer::status(sequence);
            }
            b"resp" => {
                // Only the lobby is ever pinged for real: the game asks whether its own line
                // is up when the other player goes quiet. The lobby answers while a
                // connection to it is open; any other address never answers.
                let reachable = self.sessions.values().any(|s| s.stream.is_some());
                if let Some(p) = self.pings.get_mut(&handle) {
                    p.polls += 1;
                    let answers = p.target == *self.server.ip() && reachable;
                    if p.polls >= PING_POLLS && room >= PING_HEADER {
                        let p = self.pings.remove(&handle).unwrap();
                        if answers {
                            let mut out = Vec::with_capacity(PING_HEADER + p.payload.len());
                            out.extend_from_slice(&u32::from(p.target).to_le_bytes());
                            out.extend_from_slice(&1u32.to_le_bytes());
                            out.extend_from_slice(&p.sequence.to_le_bytes());
                            out.extend_from_slice(&0u32.to_le_bytes());
                            out.extend_from_slice(&p.payload);
                            out.truncate(room);
                            return Answer::out(out);
                        }
                    }
                }
            }
            _ => {}
        }
        Answer::default()
    }
}

impl Session {
    /// The next whole message, if one has arrived and fits in `room`. One read of the socket
    /// per call at most (the caller runs on the game's VBlank). A size that cannot be a
    /// message closes the connection; a message larger than `room` can never be handed over
    /// and is dropped.
    fn receive(&mut self, room: usize) -> Option<Vec<u8>> {
        if let Some(stream) = self.stream.as_mut().filter(|_| self.held.len() < HELD_MAX) {
            let mut buf = [0u8; READ_CHUNK];
            match stream.read(&mut buf) {
                Ok(0) => self.stream = None,
                Ok(n) => self.held.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
                Err(_) => self.stream = None,
            }
        }
        if self.held.len() < MESSAGE_HEADER {
            return None;
        }
        let size = u32::from_be_bytes(self.held[8..12].try_into().unwrap()) as usize;
        if !(MESSAGE_HEADER..=MESSAGE_MAX).contains(&size) {
            eprintln!("[net] bad message size {size}: connection closed");
            *self = Session::default();
            return None;
        }
        if self.held.len() < size {
            return None;
        }
        if size > room {
            eprintln!("[net] a {size}-byte message does not fit the game's {room}: dropped");
            self.held.drain(..size);
            return None;
        }
        Some(self.held.drain(..size).collect())
    }
}

/// Write all of `bytes` to a non-blocking stream (lobby messages are small; a full socket
/// buffer is waited out for a few milliseconds at most). False when not all of it went: the
/// caller closes the connection, which is no longer at a message boundary.
fn send_all(stream: &mut TcpStream, bytes: &[u8]) -> bool {
    let mut sent = 0;
    let mut waits = 0;
    while sent < bytes.len() {
        match stream.write(&bytes[sent..]) {
            Ok(0) => return false,
            Ok(n) => sent += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock && waits < SEND_WAITS => {
                waits += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return false,
        }
    }
    true
}

/// A login message (`auth` to the lobby, `AUTH` to the buddy server) with this run's device id
/// added as a `DID` line; anything else unchanged.
fn with_device(message: &[u8], device: &str) -> Vec<u8> {
    let login = message.len() > MESSAGE_HEADER
        && message.last() == Some(&0)
        && (message.starts_with(b"auth") || message.starts_with(b"AUTH"));
    if !login {
        return message.to_vec();
    }
    let mut wire = message[..message.len() - 1].to_vec();
    wire.extend_from_slice(format!("DID={device}\n\0").as_bytes());
    let size = wire.len() as u32;
    wire[8..12].copy_from_slice(&size.to_be_bytes());
    wire
}

fn field<'a>(message: &'a [u8], key: &str) -> Option<&'a str> {
    let body = std::str::from_utf8(message.get(MESSAGE_HEADER..)?).ok()?;
    body.split(['\n', '\0'])
        .filter_map(|line| line.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn add_field(message: &[u8], key: &str, value: &str) -> Option<Vec<u8>> {
    if message.len() < MESSAGE_HEADER + 1 || message.last() != Some(&0) {
        return None;
    }
    let mut wire = message[..message.len() - 1].to_vec();
    wire.extend_from_slice(format!("{key}={value}\n\0").as_bytes());
    if wire.len() > MESSAGE_MAX {
        return None;
    }
    let size = wire.len() as u32;
    wire[8..12].copy_from_slice(&size.to_be_bytes());
    Some(wire)
}

#[cfg(test)]
fn wire_message(typ: [u8; 4], fields: &[(&str, &str)]) -> Vec<u8> {
    let mut wire = Vec::with_capacity(64);
    wire.extend_from_slice(&typ);
    wire.extend_from_slice(&[0; 8]);
    for &(key, value) in fields {
        wire.extend_from_slice(format!("{key}={value}\n").as_bytes());
    }
    wire.push(0);
    let size = wire.len() as u32;
    wire[8..12].copy_from_slice(&size.to_be_bytes());
    wire
}

/// The bytes up to the first NUL.
fn cstr(data: &[u8]) -> &[u8] {
    data.split(|&b| b == 0).next().unwrap_or(&[])
}

/// The lobby message fields whose values the trace shows: what the search and the race
/// setup need to be followed. Every other value (names, passwords, device and session
/// tokens, addresses) shows as `KEY=…`.
const TRACED_FIELDS: &[&str] = &[
    "KIND", "QMFP", "S3B", "S3V", "S3R", "S3NO", "P1", "P2", "RLYPORT", "RLYROLE",
];

/// A request's data for the trace: a lobby message's type, size and fields (values only for
/// [`TRACED_FIELDS`]), a short string, or its length.
fn describe(data: &[u8]) -> String {
    let text = cstr(data);
    if data.len() >= MESSAGE_HEADER && data[..4].iter().all(|b| b.is_ascii_graphic()) {
        let body = String::from_utf8_lossy(&data[MESSAGE_HEADER..]);
        let fields: Vec<String> = body
            .split(['\n', '\0'])
            .filter_map(|line| line.split_once('='))
            .take(24)
            .map(|(key, value)| {
                let key: String = key
                    .chars()
                    .filter(char::is_ascii_graphic)
                    .take(16)
                    .collect();
                if TRACED_FIELDS.contains(&key.as_str()) {
                    let value: String = value
                        .chars()
                        .filter(char::is_ascii_graphic)
                        .take(32)
                        .collect();
                    format!("{key}={value}")
                } else {
                    format!("{key}=…")
                }
            })
            .collect();
        format!(
            "{}[{}] {}",
            String::from_utf8_lossy(&data[..4]),
            data.len(),
            fields.join(" ")
        )
    } else if !text.is_empty() && text.len() < 64 && text.iter().all(|b| (0x20..0x7f).contains(b)) {
        format!("{:?}", String::from_utf8_lossy(text))
    } else {
        format!("{} bytes", data.len())
    }
}

/// 32 random hex digits (the standard library's per-process hash keys and the clock).
fn random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut s = String::new();
    for salt in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            h.write_u128(t.as_nanos());
        }
        s.push_str(&format!("{:016x}", h.finish()));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn id(service: &[u8; 4], function: &[u8; 4]) -> u32 {
        let i = FUNCTIONS
            .iter()
            .position(|f| f.0 == service && f.1 == function)
            .unwrap();
        FIRST_FUNCTION + i as u32
    }

    fn sockaddr(a: SocketAddrV4) -> Vec<u8> {
        let mut s = vec![0u8; SOCKADDR];
        s[0] = AF_INET;
        s[2..4].copy_from_slice(&a.port().to_be_bytes());
        s[4..8].copy_from_slice(&a.ip().octets());
        s
    }

    #[test]
    fn the_trace_shows_no_account_device_or_session_secret() {
        let login = wire_message(
            *b"auth",
            &[
                ("NAME", "SentinelName"),
                ("PASS", "SentinelPass"),
                ("MID", "SentinelMac"),
            ],
        );
        let login = with_device(&login, "SentinelDevice");
        let session = wire_message(
            *b"+ses",
            &[
                ("P1", "2"),
                ("RLYTOK", "SentinelToken"),
                ("SESSTOK", "SentinelSess"),
            ],
        );
        for message in [&login, &session] {
            let line = describe(message);
            assert!(!line.contains("Sentinel"), "{line}");
        }
        assert!(describe(&login).starts_with("auth["));
        assert!(describe(&login).contains("NAME=… PASS=…"));
        assert!(describe(&session).contains("P1=2"));
    }

    #[test]
    fn any_ipv4_server_by_address_or_name() {
        for (spec, dialled) in [
            // This machine, the local network and the internet alike.
            ("127.0.0.1:11000", Some("127.0.0.1:11000")),
            ("192.168.1.20:11000", Some("192.168.1.20:11000")),
            ("203.0.113.7:11000", Some("203.0.113.7:11000")),
            // A name is looked up; its IPv4 address is the one dialled.
            ("localhost:11000", Some("127.0.0.1:11000")),
            // No IPv4 address, or no port: no service.
            ("[::1]:11000", None),
            ("127.0.0.1", None),
        ] {
            let server = Net::new(spec, false).map(|n| n.server().to_string());
            assert_eq!(server.as_deref(), dialled, "{spec}");
        }
    }

    #[test]
    fn table_entries_name_their_ids() {
        let t = Net::table();
        assert_eq!(t.len(), FUNCTIONS.len() * 16);
        let word = |i: usize| u32::from_le_bytes(t[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(word(1), fourcc(b"netw"));
        assert_eq!(word(2), fourcc(b"crea"));
        assert_eq!(word(3), FIRST_FUNCTION);
        let last = (FUNCTIONS.len() - 1) * 4;
        assert_eq!(word(last), FUNCTIONS.len() as u32 - 1);
        assert_eq!(word(last + 3), FIRST_FUNCTION + FUNCTIONS.len() as u32 - 1);
    }

    #[test]
    fn network_is_up_between_start_and_shutdown() {
        let mut n = Net::new("127.0.0.1:1", false).unwrap();
        let stat =
            |n: &mut Net, q: &[u8; 4]| n.call(id(b"netw", b"stat"), [0, fourcc(q)], &[], 0).status;
        assert_eq!(stat(&mut n, b"conn"), 0);
        n.call(id(b"netw", b"star"), [0, 0], b"mc0:Broadband#0\0", 0);
        assert_eq!(stat(&mut n, b"conn"), 1);
        assert_eq!(stat(&mut n, b"host"), 2);
        assert_eq!(stat(&mut n, b"addr"), 0x7f00_0001);
        n.call(id(b"netw", b"shut"), [0, 0], &[], 0);
        assert_eq!(stat(&mut n, b"onln"), 0);
        let list = n.call(id(b"netw", b"list"), [0, 0], b"mc0:\0", 4 * CONFIG_ENTRY);
        assert_eq!(list.status, 1);
        assert_eq!(&list.out[CONFIG_PATH..CONFIG_PATH + 15], b"mc0:Broadband#0");
        assert_eq!(
            n.call(id(b"netw", b"list"), [0, 0], b"mc1:\0", 4 * CONFIG_ENTRY)
                .status,
            0
        );
    }

    #[test]
    fn session_hands_over_one_message_at_a_time_and_only_dials_the_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(server) = listener.local_addr().unwrap() else {
            unreachable!()
        };
        let mut n = Net::new(&server.to_string(), false).unwrap();
        let h = n.call(id(b"sess", b"crea"), [0, 0], &[], 0).status;
        // Another host is refused; the stock lobby port goes to the configured one.
        let elsewhere = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), server.port());
        assert_eq!(
            n.call(id(b"sess", b"conn"), [h, 0], &sockaddr(elsewhere), 0)
                .status,
            1
        );
        let stock = SocketAddrV4::new(*server.ip(), STOCK_LOBBY_PORT);
        assert_eq!(
            n.call(id(b"sess", b"conn"), [h, 0], &sockaddr(stock), 0)
                .status,
            0
        );
        let (mut peer, _) = listener.accept().unwrap();
        let recv = |n: &mut Net| n.call(id(b"sess", b"recv"), [h, 0], &[], 0x1000).out;
        assert_eq!(recv(&mut n), CONNECTED_MESSAGE);
        assert!(recv(&mut n).is_empty());
        // Two messages in one write, the second one split.
        let one = b"addr\0\0\0\0\0\0\0\x10A=1\0";
        let two = b"skey\0\0\0\0\0\0\0\x0fB=\0";
        peer.write_all(one).unwrap();
        peer.write_all(&two[..5]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(recv(&mut n), one);
        assert!(recv(&mut n).is_empty());
        peer.write_all(&two[5..]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(recv(&mut n), two);
        // A send goes out as given; a login gets the device line.
        assert_eq!(
            n.call(id(b"sess", b"send"), [h, 0], one, 0).status,
            one.len() as u32
        );
        let mut got = [0u8; 16];
        peer.read_exact(&mut got).unwrap();
        assert_eq!(&got, one);
        let stat = n.call(id(b"sess", b"stat"), [h, 0], &[], 32).out;
        assert_eq!(&stat[2..4], &server.port().to_be_bytes());
    }

    #[test]
    fn account_is_generated_per_run_and_fits_the_game() {
        let mut n = Net::new("127.0.0.1:1", false).unwrap();
        let name = n.call(ACCOUNT_NAME, [0, 0], &[], 17).out;
        assert_eq!(name.last(), Some(&0));
        assert!(name.len() <= 17 && name.starts_with(b"Rider"));
        assert!(name[..name.len() - 1].iter().all(u8::is_ascii_alphanumeric));
        assert_eq!(
            n.call(ACCOUNT_PASSWORD, [0, 0], &[], 17).out,
            b"anonymous\0"
        );
        // No room, no string.
        assert!(n.call(ACCOUNT_NAME, [0, 0], &[], 4).out.is_empty());
    }

    #[test]
    fn login_messages_carry_the_device_id() {
        let auth = b"auth\0\0\0\0\0\0\0\x14NAME=x\n\0";
        let wire = with_device(auth, "00ff");
        assert_eq!(&wire[12..], b"NAME=x\nDID=00ff\n\0");
        assert_eq!(
            u32::from_be_bytes(wire[8..12].try_into().unwrap()) as usize,
            wire.len()
        );
        let other = b"pers\0\0\0\0\0\0\0\x14NAME=x\n\0";
        assert_eq!(with_device(other, "00ff"), other);
    }

    #[test]
    fn ping_answers_for_the_lobby_while_connected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(server) = listener.local_addr().unwrap() else {
            unreachable!()
        };
        let mut n = Net::new(&server.to_string(), false).unwrap();
        let lobby = u32::from(*server.ip());
        let h = n.call(id(b"ping", b"crea"), [0, 0], &[], 0).status;
        // Not connected to the lobby: no answer, and the request is dropped.
        n.call(id(b"ping", b"requ"), [h, lobby], b"abcd", 0);
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
        // Connected: the header (address, time, the request's sequence number, spare), then
        // the payload, on the second poll.
        let s = n.call(id(b"sess", b"crea"), [0, 0], &[], 0).status;
        let mut to = [0u8; 16];
        to[1] = AF_INET;
        to[2..4].copy_from_slice(&server.port().to_be_bytes());
        to[4..8].copy_from_slice(&server.ip().octets());
        assert_eq!(n.call(id(b"sess", b"conn"), [s, 0], &to, 0).status, 0);
        let sequence = n.call(id(b"ping", b"requ"), [h, lobby], b"abcd", 0).status;
        assert_ne!(sequence, 0);
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
        let out = n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out;
        assert_eq!(out.len(), PING_HEADER + 4);
        assert_eq!(out[0..4], lobby.to_le_bytes());
        assert_eq!(out[8..12], sequence.to_le_bytes());
        assert_eq!(&out[16..], b"abcd");
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
        // Another address never answers.
        n.call(id(b"ping", b"requ"), [h, 0x0a00_0001], b"abcd", 0);
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
        assert!(n.call(id(b"ping", b"resp"), [h, 0], &[], 64).out.is_empty());
    }
}

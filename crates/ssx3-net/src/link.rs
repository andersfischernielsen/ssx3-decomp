//! The race link: the game's `gmut` (set up a connection to the other player) and `gmlk` (the
//! packet link over it) requests, carried over UDP through the lobby's relay.
//!
//! The lobby pairs two players with a `+ses` message that names a relay port on the lobby
//! host, a role (`0` or `1`) and a token ([`Route`]). Each side enrols its socket with the
//! relay (`SSX3RLY2` + role + token, answered by a challenge `SSX3CHL1` + role + 8 bytes, which
//! is proven with `SSX3PRF1` + role + the 8 bytes + token); from then on the relay forwards
//! the four datagram kinds between the two sockets: `O5HI` (hello, from the connecting side
//! until answered), `O5OK` (its answer), `O5KA` + acknowledgement + times (keep-alive, four
//! times a second and whenever a new packet has arrived; the times are [`RoundTrip`]'s) and
//! `O5PK`, the game's packets.
//!
//! The game was given a link that loses nothing and keeps the order (its own layer above
//! covers one lost packet, not a run of them: four in a row end the race with "The connection
//! to your opponent has been lost"). UDP through a relay gives neither: [`crate::reliable`]
//! repeats every packet until the other side acknowledges it, and hands packets to the game in
//! order, once each.
//!
//! A thread per connection reads the socket ([`Wire::read`]), so datagrams are acknowledged and
//! timed as they arrive and not at the next VBlank. A packet the game could not have sent is
//! dropped there ([`crate::packet::check`]). The game may stop taking packets (its window held
//! still); what waits for it is bounded ([`BACKLOG_MAX`]), and so is everything kept for the
//! report. A link that would need more fails instead ([`Wire::fail`]): nothing is acknowledged
//! that is not kept, and the game sees the connection gone.
//!
//! What the game sees is what `DRTYSCKF.IRX` gave it: `gmut/comp` turns non-zero once the
//! other side has answered; `gmlk/send` takes one packet and reports the bytes accepted so
//! far in the link's status area; `gmlk/recv` arms one record in the game's memory, which is
//! filled with whole packets when some have arrived ([`Links::pump`], every VBlank); and
//! `gmlk/stat` gives the link's clock, latency (the game sets its send limit by it, and
//! [`crate::delay`] decides it), last-receive time and state. The memory writes are
//! returned as [`Write`]s for the caller to apply.

use crate::delay::Delay;
use crate::level::Level;
use crate::packet;
use crate::reliable::{Full, Refused, Reliable, PACKET, UNACKED_MAX};
use ssx3_core::input_wait;
use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Bytes to put in the game's memory at an address.
pub type Write = (u32, Vec<u8>);

const REGISTER: &[u8; 8] = b"SSX3RLY2";
const CHALLENGE: &[u8; 8] = b"SSX3CHL1";
const PROOF: &[u8; 8] = b"SSX3PRF1";
const CHALLENGE_BYTES: usize = 8;
/// The relay token a session names: this many lowercase hex digits.
pub(crate) const TOKEN_BYTES: usize = 32;

const HELLO: &[u8; 4] = b"O5HI";
const HELLO_ANSWER: &[u8; 4] = b"O5OK";
const KEEP_ALIVE: &[u8; 4] = b"O5KA";

/// Enrolment and hello are repeated this often until answered; enrolment is given up after
/// `REGISTER_FOR` (the relay's own bound).
const RETRY: Duration = Duration::from_millis(250);
const REGISTER_FOR: Duration = Duration::from_secs(30);
const KEEP_ALIVE_EVERY: Duration = Duration::from_millis(250);
/// With a trace, [`Util::report`] is logged this often while the connection is up.
const REPORT_EVERY: Duration = Duration::from_secs(30);
/// The reading thread looks this often whether the connection is gone.
const READ_WAIT: Duration = Duration::from_millis(50);
/// Bytes of the other side's packets that may wait for the game (taken off the link, not yet
/// in the game's memory). The game takes them every VBlank while it runs; the other side sends
/// about 3.4 KB a second of pad input (a 28-byte packet at 120 a second), so this is over a
/// minute of a game that has stopped taking them. Past it the link fails, unacknowledged.
const BACKLOG_MAX: usize = 256 * 1024;
/// The round trips the report's median and 95th percentile are taken from: the last this
/// many, about the half minute between two reports ([`REPORT_EVERY`]) at one a VBlank at 120.
const TRIP_SAMPLES: usize = 4096;

/// `O5KA`: the acknowledgement, then the times.
const KEEP_ALIVE_ACK: usize = 4;
/// The times in `O5KA` and `O5PK`: tick, echo, latency.
const TIMES: usize = 10;
/// A round trip longer than this is not believed (`DRTYSCKF.IRX`'s bound).
const ROUND_TRIP_MAX: u32 = 2500;
/// After a longer gap between two reads (the host stopped us) the waiting datagrams say how long
/// that was, not the link: their times are left out.
const STALL: Duration = Duration::from_millis(100);
/// With this long (ms) since the last measurement, the smoothing starts again.
const SMOOTH_SPAN: i64 = 1024;

/// `gmut/conn` modes: bit 0 listens, bit 1 connects (and sends the hellos).
const MODE_CONNECT: u32 = 2;
/// What `gmut/comp` answers once connected: this with the `gmut` handle in the low bits.
/// `gmlk/crea` is given it back.
const COMM_REF: u32 = 0x00c0_0000;

/// `gmlk/stat`: the link's status block.
pub(crate) const STAT_BYTES: usize = 0x150;
const STAT_NOW: usize = 0;
/// In ms, what the other side tells us ([`RoundTrip::reported`]).
const STAT_LATENCY: usize = 0xc;
const STAT_LAST_RECEIVE: usize = 0x20;
const STAT_CONNECTED: usize = 0x44;
const STAT_OPEN: usize = 0x45;

/// A receive record in the game's memory: a 16-byte header {address of the trailer, 0,
/// sequence, bytes}, the packets, padding to 16 bytes and a trailer {address of the record,
/// 0, sequence, bytes}.
const RECORD_HEADER: usize = 16;

/// The relay route of the current pairing, from the lobby's `+ses` message.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    port: u16,
    role: u8,
    token: String,
}

impl Route {
    /// The route a checked session names (`crate::setup::Session`).
    pub(crate) fn new(port: u16, role: u8, token: String) -> Route {
        Route { port, role, token }
    }

    fn register(&self) -> Vec<u8> {
        let mut d = REGISTER.to_vec();
        d.push(self.role);
        d.extend_from_slice(self.token.as_bytes());
        d
    }

    /// The proof for a challenge datagram of this role; `None` for anything else.
    fn proof(&self, datagram: &[u8]) -> Option<Vec<u8>> {
        let nonce = datagram
            .strip_prefix(CHALLENGE)?
            .strip_prefix(&[self.role])?;
        if nonce.len() != CHALLENGE_BYTES {
            return None;
        }
        let mut d = PROOF.to_vec();
        d.push(self.role);
        d.extend_from_slice(nonce);
        d.extend_from_slice(self.token.as_bytes());
        Some(d)
    }
}

/// The round trip to the other side, measured as `DRTYSCKF.IRX` does: each side sends its
/// clock and the other's last one, moved on by the time it was held; the difference on return
/// is the round trip, smoothed by the time between measurements, with its mean deviation.
/// Milliseconds of the link clock, which is never 0.
#[derive(Default)]
struct RoundTrip {
    /// The other side's clock, and ours when it arrived.
    heard: Option<(u32, u32)>,
    measured_at: u32,
    average: i64,
    deviation: i64,
    /// The latency the other side gives us: its [`RoundTrip::latency`].
    reported: u16,
    /// The latency to give the other side, once [`Delay`] has one.
    wanted: Option<u16>,
    /// The newest of the other side's clocks heard: an older datagram that arrives later
    /// changes neither the latency taken nor the clock echoed.
    newest: Option<u32>,
    trips: Trips,
    /// Round trips left out because this side had stalled: how many, and the longest.
    left_out: (u32, u32),
}

impl RoundTrip {
    /// Half the round trip and its deviation: what one way takes.
    /// Never 0, which the game takes for a link that needs less than its usual limit.
    fn measured(&self) -> u16 {
        ((self.average + self.deviation + 1) / 2).max(1) as u16
    }

    /// The latency the other side's game is to go by.
    fn latency(&self) -> u16 {
        self.wanted.unwrap_or(self.measured())
    }

    /// How long to wait for an answer before sending again: the round trip, with room for its
    /// usual variation and for the next VBlank, which is when we send.
    fn resend_after(&self, vblank: Duration) -> Duration {
        let trip = Duration::from_millis((self.average + 4 * self.deviation) as u64);
        (trip + vblank).max(2 * vblank)
    }

    fn times(&self, now: u32) -> [u8; TIMES] {
        let echo = self
            .heard
            .map_or(0, |(theirs, at)| theirs.wrapping_add(now.wrapping_sub(at)));
        let mut d = [0; TIMES];
        d[..4].copy_from_slice(&now.to_le_bytes());
        d[4..8].copy_from_slice(&echo.to_le_bytes());
        d[8..].copy_from_slice(&self.latency().to_le_bytes());
        d
    }

    /// The times of a datagram (none from a side that does not send them), read after a stall
    /// of ours or not. After a stall the other side's clock is not echoed either, so it does
    /// not measure our stall. The round trip, if it gave one.
    fn receive(&mut self, times: &[u8], now: u32, stalled: bool) -> Option<u32> {
        if times.len() < TIMES {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes(times[at..at + 4].try_into().unwrap());
        let (theirs, echo) = (word(0), word(4));
        // One that a newer datagram has overtaken reports an old latency and an old clock.
        let newer = self
            .newest
            .is_none_or(|last| theirs.wrapping_sub(last) as i32 >= 0);
        if newer {
            self.newest = Some(theirs);
            self.reported = u16::from_le_bytes([times[8], times[9]]);
        }
        if stalled {
            self.heard = None;
        } else if newer {
            self.heard = Some((theirs, now));
        }
        let trip = now.wrapping_sub(echo);
        if echo == 0 || trip > ROUND_TRIP_MAX {
            return None;
        }
        if stalled {
            self.left_out = (self.left_out.0 + 1, self.left_out.1.max(trip));
            return None;
        }
        self.trips.add(trip);
        let measured = Some(trip);
        let (trip, gap) = (
            trip as i64,
            now.wrapping_sub(self.measured_at).max(10) as i64,
        );
        self.measured_at = now;
        if self.trips.count == 1 || gap >= SMOOTH_SPAN {
            (self.average, self.deviation) = (trip, 0);
            return measured;
        }
        let blend = |old: i64, new: i64| ((SMOOTH_SPAN - gap) * old + gap * new) / SMOOTH_SPAN;
        self.deviation = blend(self.deviation, (trip - self.average).abs());
        self.average = blend(self.average, trip);
        measured
    }
}

/// The round trips measured, for the report: how many, the shortest and the longest, and the
/// last [`TRIP_SAMPLES`].
#[derive(Default)]
struct Trips {
    count: u32,
    min: u32,
    max: u32,
    last: VecDeque<u32>,
}

impl Trips {
    fn add(&mut self, trip: u32) {
        if self.last.len() == TRIP_SAMPLES {
            self.last.pop_front();
        }
        self.last.push_back(trip);
        self.min = if self.count == 0 {
            trip
        } else {
            self.min.min(trip)
        };
        self.max = self.max.max(trip);
        self.count += 1;
    }

    /// The `p`th percentile of the last ones (0 before any).
    fn percentile(&self, p: usize) -> u32 {
        let mut last: Vec<u32> = self.last.iter().copied().collect();
        last.sort_unstable();
        last.get((last.len().max(1) - 1) * p / 100)
            .copied()
            .unwrap_or(0)
    }
}

/// A connection's UDP socket to the relay, and what the game's thread and the one that reads
/// the socket share.
struct Wire {
    /// The `gmut` handle, for the log.
    util: u32,
    socket: UdpSocket,
    relay: SocketAddr,
    route: Route,
    /// Where the link clock starts ([`clock`]).
    epoch: Instant,
    closed: AtomicBool,
    state: Mutex<WireState>,
}

struct WireState {
    connected: bool,
    last_receive: u32,
    reliable: Reliable,
    round_trip: RoundTrip,
    level: Level,
    /// Packets that have arrived, for the next [`Links::pump`], and their bytes.
    ready: Vec<Vec<u8>>,
    ready_bytes: usize,
    /// Bytes the game's thread holds for the game besides: the packets before its link and
    /// those its link has not yet put in the game's memory (as of the last [`Links::pump`] or
    /// receive armed, never fewer).
    backlog: usize,
    /// Packets the game could not have taken ([`packet::check`]); the first ends the link.
    rejected: u32,
    /// Why the connection failed; it is closed for good ([`Wire::fail`]).
    failed: Option<String>,
}

/// The link clock: milliseconds since the service started (never 0).
fn clock(epoch: Instant) -> u32 {
    epoch.elapsed().as_millis() as u32 + 1
}

impl Wire {
    fn state(&self) -> MutexGuard<'_, WireState> {
        self.state.lock().unwrap()
    }

    fn send(&self, datagram: &[u8]) {
        let _ = self.socket.send_to(datagram, self.relay);
    }

    /// Ends the connection for good, for `reason`: the reading thread stops, nothing more is
    /// sent or acknowledged, and the game is told the link is no longer connected or open
    /// ([`Links::stat`], [`Links::complete`]), as for one the other side has left.
    fn fail(&self, s: &mut WireState, reason: String) {
        if s.failed.is_some() {
            return;
        }
        eprintln!("[net] race link {}: failed: {reason}", self.util);
        s.connected = false;
        s.failed = Some(reason);
        self.closed.store(true, Relaxed);
    }

    /// Every packet the other side has not acknowledged.
    fn send_packets(&self, s: &mut WireState) {
        let times = s.round_trip.times(clock(self.epoch));
        for d in s.reliable.datagrams(&times, Instant::now()) {
            self.send(&d);
        }
    }

    /// The acknowledgement and the times, without packets.
    fn keep_alive(&self, s: &mut WireState) {
        s.reliable.owe_ack = false;
        let ack = s.reliable.ack().to_le_bytes();
        let times = s.round_trip.times(clock(self.epoch));
        self.send(&[KEEP_ALIVE, &ack[..], &times].concat());
    }

    /// The reading thread: takes datagrams as they arrive, until the connection is closed.
    fn read(&self) {
        let mut buf = [0u8; 2048];
        let (mut read_at, mut stalled) = (Instant::now(), false);
        while !self.closed.load(Relaxed) {
            let got = self.socket.recv_from(&mut buf);
            let gap = read_at.elapsed();
            read_at += gap;
            // What had piled up by the end of a stall is read without waiting.
            stalled = gap > STALL || stalled && gap < Duration::from_millis(1);
            match got {
                // Only the relay is listened to.
                Ok((n, from)) if from == self.relay => self.take(&buf[..n], stalled),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => std::thread::sleep(READ_WAIT),
            }
        }
    }

    fn take(&self, datagram: &[u8], stalled: bool) {
        if let Some(proof) = self.route.proof(datagram) {
            return self.send(&proof);
        }
        let Some((kind, body)) = datagram.split_first_chunk::<4>() else {
            return;
        };
        let now = clock(self.epoch);
        let s = &mut *self.state();
        if s.failed.is_some() {
            return;
        }
        match kind {
            HELLO => {
                self.send(HELLO_ANSWER);
                s.connected = true;
            }
            HELLO_ANSWER => s.connected = true,
            KEEP_ALIVE => {
                let Some((ack, times)) = body.split_at_checked(KEEP_ALIVE_ACK) else {
                    return;
                };
                s.reliable
                    .acknowledge(u32::from_le_bytes(ack.try_into().unwrap()));
                if let Some(trip) = s.round_trip.receive(times, now, stalled) {
                    s.level.trip(trip);
                }
            }
            PACKET => {
                let waiting = s.ready_bytes + s.backlog;
                let room = BACKLOG_MAX.saturating_sub(waiting);
                let (times, packets) = match s.reliable.receive(body, TIMES, room) {
                    Ok(taken) => taken,
                    Err(Refused::NotWhole) => return,
                    Err(Refused::NoRoom) => {
                        let reason = format!(
                            "the game has not taken {waiting} bytes of the other side's packets \
                             (at most {BACKLOG_MAX} wait)"
                        );
                        return self.fail(s, reason);
                    }
                };
                s.connected = true;
                if let Some(trip) = s.round_trip.receive(times, now, stalled) {
                    s.level.trip(trip);
                }
                if let Some(why) = packets.iter().find_map(|p| packet::check(p).err()) {
                    // Skipping it would leave a hole in what the game was sent (a missing pad
                    // sample shifts every later one), so the race ends here instead.
                    s.rejected += 1;
                    let reason =
                        format!("the other side sent a packet the game cannot take ({why:?})");
                    return self.fail(s, reason);
                }
                if !packets.is_empty() {
                    let inputs = packets.iter().filter(|p| is_input(p)).count() as u32;
                    let since_step = input_wait::since_step();
                    s.level.arrived(inputs, input_wait::counts(), since_step);
                    s.ready_bytes += packets.iter().map(Vec::len).sum::<usize>();
                    s.ready.extend(packets);
                    self.keep_alive(s);
                }
            }
            _ => return,
        }
        s.last_receive = now;
    }
}

/// One `gmut` connection.
struct Util {
    wire: Arc<Wire>,
    mode: u32,
    since: Instant,
    registered: Option<Instant>,
    said: Option<Instant>,
    reported: Instant,
    /// The other side has been seen to be there (for the log).
    met: bool,
    /// Packets that arrived before the game made its link.
    early: Vec<Vec<u8>>,
    delay: Delay,
}

impl Drop for Util {
    fn drop(&mut self) {
        self.wire.closed.store(true, Relaxed);
    }
}

impl Util {
    /// One line on how the connection did: the game's steps that ran and that waited for input,
    /// its send limit, packets the timer sent again, the round trip (shortest and longest of
    /// all, median and 95th percentile of the last [`TRIP_SAMPLES`]) and the packets dropped.
    fn report(&self, wire: &WireState, handle: u32, when: &str) {
        let s = input_wait::counts();
        let (steps, rt) = (s.ran + s.waited, &wire.round_trip);
        let trips = &rt.trips;
        eprintln!(
            "[net] race link {handle} {when}: steps ran {} waited {} ({:.2} %) longest wait {}, \
             send limit {} ticks (first {}, most {}), resent {}, round trip ms min {} median {} \
             p95 {} max {} of {} (left out {}, longest {}), latency ms ours {} theirs {}, \
             held back {} ms, rejected {}",
            s.ran,
            s.waited,
            100.0 * s.waited as f64 / steps.max(1) as f64,
            s.longest,
            s.delay,
            s.delay_first,
            s.delay_max,
            wire.reliable.resent,
            trips.min,
            trips.percentile(50),
            trips.percentile(95),
            trips.max,
            trips.count,
            rt.left_out.0,
            rt.left_out.1,
            rt.latency(),
            rt.reported,
            wire.level.held.as_millis(),
            wire.rejected,
        );
    }
}

/// One `gmlk` link over a `gmut` connection.
struct Link {
    util: u32,
    status: u32,
    room: usize,
    sent: u32,
    armed: Option<u32>,
    sequence: u32,
    waiting: Vec<Vec<u8>>,
    /// Packets of the other player's input the game has been given.
    inputs: u32,
}

/// All race links of the service.
pub struct Links {
    server: Ipv4Addr,
    /// This host's address on the interface that reaches the lobby (taken from the lobby
    /// connection). The race link's socket is bound to it and to nothing wider.
    pub local: Ipv4Addr,
    trace: bool,
    epoch: Instant,
    pub route: Option<Route>,
    utils: HashMap<u32, Util>,
    links: HashMap<u32, Link>,
    /// How much longer the present VBlank is to last ([`Level`]).
    pub hold_back: Duration,
}

impl Links {
    pub fn new(server: Ipv4Addr, trace: bool) -> Links {
        Links {
            server,
            local: Ipv4Addr::LOCALHOST,
            trace,
            epoch: Instant::now(),
            route: None,
            utils: HashMap::new(),
            links: HashMap::new(),
            hold_back: Duration::ZERO,
        }
    }

    /// `gmut/conn`: open the socket of `util` towards the pairing's relay. The address the
    /// game names is not used: the relay on the lobby host is the only peer.
    pub fn connect(&mut self, util: u32, mode: u32) {
        self.utils.remove(&util);
        let Some(route) = &self.route else {
            eprintln!("[net] race link: the lobby named no relay; not connecting");
            return;
        };
        // Bound to the one interface the lobby connection uses (the loopback one for a lobby
        // on this host), never to every interface.
        let relay = SocketAddr::V4(SocketAddrV4::new(self.server, route.port));
        ssx3_core::input_wait::reset();
        let socket = UdpSocket::bind((self.local, 0)).and_then(|s| {
            s.set_read_timeout(Some(READ_WAIT))?;
            Ok(s)
        });
        match socket {
            Ok(socket) => {
                if self.trace {
                    eprintln!(
                        "[net] race link {util}: mode {mode:#x}, relay {relay}, role {}",
                        route.role as char
                    );
                }
                let wire = Arc::new(Wire {
                    util,
                    socket,
                    relay,
                    route: route.clone(),
                    epoch: self.epoch,
                    closed: AtomicBool::new(false),
                    state: Mutex::new(WireState {
                        connected: false,
                        last_receive: 0,
                        reliable: Reliable::new(),
                        round_trip: RoundTrip::default(),
                        level: Level::default(),
                        ready: Vec::new(),
                        ready_bytes: 0,
                        backlog: 0,
                        rejected: 0,
                        failed: None,
                    }),
                });
                std::thread::spawn({
                    let wire = wire.clone();
                    move || wire.read()
                });
                self.utils.insert(
                    util,
                    Util {
                        wire,
                        mode,
                        since: Instant::now(),
                        registered: None,
                        said: None,
                        reported: Instant::now(),
                        met: false,
                        early: Vec::new(),
                        delay: Delay::default(),
                    },
                );
            }
            Err(e) => eprintln!("[net] race link: no socket: {e}"),
        }
    }

    /// `gmut/comp`: the connection's reference once the other side has answered, else 0.
    pub fn complete(&self, util: u32) -> u32 {
        match self.utils.get(&util) {
            Some(u) if u.wire.state().connected => COMM_REF | util,
            _ => 0,
        }
    }

    /// `gmlk/crea`: link `handle` over the connection `comm` refers to, with a buffer of
    /// `size` bytes and its status area at the address in `data`. False when `comm` is not a
    /// connection's reference.
    pub fn create(&mut self, handle: u32, comm: u32, size: u32, data: &[u8]) -> bool {
        let util = comm & 0xffff;
        if comm & !0xffff != COMM_REF || !self.utils.contains_key(&util) {
            return false;
        }
        let status = data
            .get(..4)
            .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        let room = ((size + 15) & 0x7ff0) as usize;
        let u = self.utils.get_mut(&util).unwrap();
        let waiting = std::mem::take(&mut u.early);
        u.wire.state().level = Level::default();
        if self.trace {
            eprintln!(
                "[net] race link {util}: packet link {handle}, buffer {room:#x}, {} early packets",
                waiting.len()
            );
        }
        self.links.insert(
            handle,
            Link {
                util,
                status,
                room,
                sent: 0,
                armed: None,
                sequence: 0,
                waiting,
                inputs: 0,
            },
        );
        true
    }

    pub fn is_link(&self, link: u32) -> bool {
        self.links.contains_key(&link)
    }

    /// `gmlk/stat`: the status block of `link`.
    pub fn stat(&self, link: u32) -> Vec<u8> {
        let mut out = vec![0u8; STAT_BYTES];
        out[STAT_NOW..STAT_NOW + 4].copy_from_slice(&clock(self.epoch).to_le_bytes());
        let util = self.links.get(&link).and_then(|l| self.utils.get(&l.util));
        if let Some(u) = util.map(|u| u.wire.state()).filter(|u| u.connected) {
            out[STAT_LATENCY..STAT_LATENCY + 4]
                .copy_from_slice(&u32::from(u.round_trip.reported).to_le_bytes());
            out[STAT_LAST_RECEIVE..STAT_LAST_RECEIVE + 4]
                .copy_from_slice(&u.last_receive.to_le_bytes());
            out[STAT_CONNECTED] = 1;
            out[STAT_OPEN] = 1;
        }
        out
    }

    /// `gmlk/send`: one packet to the other side. The bytes accepted, and the write that
    /// reports the running total in the link's status area.
    pub fn send(&mut self, link: u32, packet: &[u8]) -> (u32, Option<Write>) {
        let Some(l) = self.links.get_mut(&link) else {
            return (0, None);
        };
        if let Some(u) = self.utils.get(&l.util).filter(|_| whole_packet(packet)) {
            let mut s = u.wire.state();
            if s.failed.is_none() {
                match s.reliable.push(packet) {
                    Ok(()) => u.wire.send_packets(&mut s),
                    Err(Full) => {
                        let reason = format!(
                            "the other side has acknowledged none of {UNACKED_MAX} packets"
                        );
                        u.wire.fail(&mut s, reason);
                    }
                }
            }
        }
        l.sent = l.sent.wrapping_add(packet.len() as u32);
        let mut header = l.sent.to_le_bytes().to_vec();
        header.resize(16, 0);
        let write = (l.status != 0).then_some((l.status, header));
        (packet.len() as u32, write)
    }

    /// `gmlk/recv`: arm one record at `at` for `link`; filled at once when packets wait.
    pub fn arm(&mut self, link: u32, at: u32) -> Option<Write> {
        let l = self.links.get_mut(&link)?;
        l.sequence = l.sequence.wrapping_add(1);
        l.armed = Some(at);
        let write = l.deliver();
        self.publish_backlog();
        write
    }

    /// `gmlk/dest` and `gmut/dest`.
    pub fn destroy(&mut self, handle: u32) {
        self.links.remove(&handle);
        if let Some(u) = self.utils.remove(&handle) {
            u.report(&u.wire.state(), handle, "closed");
            self.links.retain(|_, l| l.util != handle);
        }
    }

    /// The periodic work, at each VBlank (`vblank` long): enrol, say hello, keep alive, repeat
    /// what is not acknowledged, and fill the armed records with what has arrived. Returns the
    /// memory writes.
    pub fn pump(&mut self, vblank: Duration) -> Vec<Write> {
        if let Some(what) = ssx3_core::refused::take() {
            self.refused(what);
        }
        let now = Instant::now();
        let due = |last: Option<Instant>, every: Duration| {
            last.is_none_or(|t| now.duration_since(t) >= every)
        };
        let mut hold_back = Duration::ZERO;
        for (handle, u) in &mut self.utils {
            let wire = u.wire.clone();
            let s = &mut *wire.state();
            if s.failed.is_some() {
                // Nothing more goes out.
            } else if s.connected {
                if self.trace && !u.met {
                    eprintln!("[net] race link {handle}: connected");
                }
                u.met = true;
                for l in self.links.values().filter(|l| l.util == *handle) {
                    let counts = input_wait::counts();
                    let measured = s.round_trip.measured();
                    u.delay.vblank(counts, l.inputs, measured, vblank);
                }
                s.round_trip.wanted = u.delay.latency(vblank);
                hold_back = hold_back.max(s.level.vblank(u.delay.limit(), vblank));
                let resend_after = s.round_trip.resend_after(vblank);
                if s.reliable.due(now, vblank, resend_after) {
                    wire.send_packets(s);
                }
                if s.reliable.owe_ack || due(u.said, KEEP_ALIVE_EVERY) {
                    u.said = Some(now);
                    wire.keep_alive(s);
                }
                if self.trace && due(Some(u.reported), REPORT_EVERY) {
                    u.reported = now;
                    u.report(s, *handle, "open");
                }
            } else {
                if now.duration_since(u.since) < REGISTER_FOR && due(u.registered, RETRY) {
                    u.registered = Some(now);
                    wire.send(&wire.route.register());
                }
                if u.mode & MODE_CONNECT != 0 && due(u.said, RETRY) {
                    u.said = Some(now);
                    wire.send(HELLO);
                }
            }
            // Still counted until the game's memory has them.
            s.backlog += std::mem::take(&mut s.ready_bytes);
            for packet in s.ready.drain(..) {
                let mut taken = false;
                for l in self.links.values_mut().filter(|l| l.util == *handle) {
                    l.waiting.push(packet.clone());
                    taken = true;
                }
                if !taken {
                    u.early.push(packet);
                }
            }
        }
        self.hold_back = hold_back;
        let writes = self.links.values_mut().filter_map(Link::deliver).collect();
        self.publish_backlog();
        writes
    }

    /// The game dropped one of the other side's packets (`what` it was reading) as one it could
    /// not take: every connection ends, as for a packet [`packet::check`] refuses.
    fn refused(&mut self, what: &str) {
        for u in self.utils.values() {
            let reason = format!("the game could not take the other side's {what}");
            u.wire.fail(&mut u.wire.state(), reason);
        }
    }

    /// Tells each connection's reading thread how many bytes of its packets the game has yet to
    /// take: those before its link, and the most any of its links has waiting.
    fn publish_backlog(&self) {
        let bytes = |q: &[Vec<u8>]| q.iter().map(Vec::len).sum::<usize>();
        for (handle, u) in &self.utils {
            let links = self.links.values().filter(|l| l.util == *handle);
            let waiting = links.map(|l| bytes(&l.waiting)).max().unwrap_or(0);
            u.wire.state().backlog = bytes(&u.early) + waiting;
        }
    }
}

impl Link {
    /// Fill the armed record with as many waiting packets as fit.
    fn deliver(&mut self) -> Option<Write> {
        let at = self.armed?;
        let room = if self.room > 0x40 {
            self.room - 0x20
        } else {
            0x100
        };
        let mut body = Vec::new();
        let mut taken = 0;
        while taken < self.waiting.len() && body.len() + self.waiting[taken].len() <= room {
            body.extend_from_slice(&self.waiting[taken]);
            taken += 1;
        }
        if taken == 0 {
            return None;
        }
        let given = self.waiting.drain(..taken);
        self.inputs += given.filter(|p| is_input(p)).count() as u32;
        self.armed = None;
        let len = body.len() as u32;
        let padded = (body.len() + 15) & !15;
        let words = |first: u32| {
            [first, 0, self.sequence, len]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        let mut record = words(at.wrapping_add((padded + RECORD_HEADER) as u32));
        record.extend_from_slice(&body);
        record.resize(RECORD_HEADER + padded, 0);
        record.extend_from_slice(&words(at));
        Some((at, record))
    }
}

/// A packet's first two bytes are its own length.
fn whole_packet(body: &[u8]) -> bool {
    body.len() >= 2 && u16::from_le_bytes([body[0], body[1]]) as usize == body.len()
}

/// Is this one of the game's packets of pad input? They go over its channel 0 (as some of the
/// set-up before the race does) and start with the pad's number of controls.
fn is_input(packet: &[u8]) -> bool {
    const CHANNEL: usize = 4;
    const CONTROLS: usize = 8;
    packet.get(CHANNEL) == Some(&0) && packet.get(CONTROLS) == Some(&24)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VBLANK: Duration = Duration::from_micros(16_683);
    const TOKENS: [&str; 2] = [
        "00112233445566778899aabbccddeeff",
        "ffeeddccbbaa99887766554433221100",
    ];

    /// The route of a checked session, as the service takes it.
    fn route(message: &[u8]) -> Option<Route> {
        crate::setup::Session::parse(message).ok().map(|s| s.route)
    }

    fn ses(port: u16, role: usize) -> Vec<u8> {
        let body = format!(
            "NAME=x\nSEED=1\nRLYPORT={port}\nRLYROLE={role}\nRLYTOK={}\n\0",
            TOKENS[role]
        );
        let mut m = b"+ses\0\0\0\0".to_vec();
        m.extend_from_slice(&(12 + body.len() as u32).to_be_bytes());
        m.extend_from_slice(body.as_bytes());
        m
    }

    /// A relay as the lobby's: enrol by register, challenge and proof, then forward the four
    /// datagram kinds between the two enrolled sockets. Runs until `rounds` datagrams.
    fn relay(socket: UdpSocket, rounds: usize) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut enrolled: [Option<SocketAddr>; 2] = [None, None];
            let mut buf = [0u8; 2048];
            for _ in 0..rounds {
                let Ok((n, from)) = socket.recv_from(&mut buf) else {
                    return;
                };
                let d = &buf[..n];
                if let Some(rest) = d.strip_prefix(REGISTER) {
                    let role = (rest[0] - b'0') as usize;
                    assert_eq!(&rest[1..], TOKENS[role].as_bytes());
                    if enrolled[role].is_none() {
                        let mut c = CHALLENGE.to_vec();
                        c.push(rest[0]);
                        c.extend_from_slice(b"12345678");
                        socket.send_to(&c, from).unwrap();
                    }
                } else if let Some(rest) = d.strip_prefix(PROOF) {
                    let role = (rest[0] - b'0') as usize;
                    assert_eq!(&rest[1..9], b"12345678");
                    assert_eq!(&rest[9..], TOKENS[role].as_bytes());
                    enrolled[role] = Some(from);
                } else if let Some(role) = enrolled.iter().position(|e| *e == Some(from)) {
                    if let Some(to) = enrolled[1 - role] {
                        socket.send_to(d, to).unwrap();
                    }
                }
            }
        })
    }

    #[test]
    fn route_comes_from_the_pairing_message() {
        let r = route(&ses(3658, 1)).unwrap();
        assert_eq!((r.port, r.role, r.token.as_str()), (3658, b'1', TOKENS[1]));
        // The proof answers only this role's challenge.
        let mut challenge = CHALLENGE.to_vec();
        challenge.extend_from_slice(b"1abcdefgh");
        let proof = r.proof(&challenge).unwrap();
        assert_eq!(&proof[..8], PROOF);
        assert_eq!(&proof[8..17], b"1abcdefgh");
        challenge[8] = b'0';
        assert_eq!(r.proof(&challenge), None);
    }

    #[test]
    fn two_sides_enrol_connect_and_exchange_packets() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let relay = relay(socket, 400);
        let mut sides: Vec<Links> = (0..2)
            .map(|role| {
                let mut l = Links::new(Ipv4Addr::LOCALHOST, false);
                l.route = route(&ses(port, role));
                l
            })
            .collect();
        // Side 0 listens, side 1 connects; no connection reference before the hello.
        sides[0].connect(7, 0x101);
        sides[1].connect(9, 0x102);
        assert_eq!(sides[0].complete(7), 0);
        let pump_until = |sides: &mut Vec<Links>, done: &dyn Fn(&Vec<Links>) -> bool| {
            let mut writes = Vec::new();
            for _ in 0..400 {
                for s in sides.iter_mut() {
                    writes.extend(s.pump(VBLANK));
                }
                if done(sides) {
                    return writes;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("not reached");
        };
        pump_until(&mut sides, &|s| {
            s[0].complete(7) != 0 && s[1].complete(9) != 0
        });
        assert_eq!(sides[0].complete(7), COMM_REF | 7);

        // A link on each side; a packet from 1 arrives in the record 0 armed.
        assert!(!sides[0].create(20, 7, 0x800, &0x0010_0000u32.to_le_bytes()));
        assert!(sides[0].create(20, COMM_REF | 7, 0x800, &0x0010_0000u32.to_le_bytes()));
        assert!(sides[1].create(30, COMM_REF | 9, 0x800, &0x0020_0000u32.to_le_bytes()));
        assert_eq!(sides[0].arm(20, 0x0030_0000), None);
        let packet = [5u8, 0, 0xaa, 0xbb, 0xcc];
        let (accepted, status) = sides[1].send(30, &packet);
        assert_eq!(accepted, 5);
        let mut total = 5u32.to_le_bytes().to_vec();
        total.resize(16, 0);
        assert_eq!(status, Some((0x0020_0000, total)));
        // It is acknowledged as it arrives, but the game's memory waits for the next VBlank.
        let sent = Instant::now();
        while !sides[1].utils[&9].wire.state().reliable.unacked.is_empty() {
            assert!(sent.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(sides[0].links[&20].armed.is_some());
        let writes = pump_until(&mut sides, &|s| s[0].links[&20].armed.is_none());
        let (at, record) = writes.last().unwrap();
        assert_eq!(*at, 0x0030_0000);
        let word = |i: usize| u32::from_le_bytes(record[i * 4..i * 4 + 4].try_into().unwrap());
        // Header {trailer address, 0, sequence 1, 5 bytes}, the packet, the trailer.
        assert_eq!([word(0), word(1), word(2), word(3)], [0x0030_0020, 0, 1, 5]);
        assert_eq!(&record[16..21], &packet);
        assert_eq!(record.len(), 48);
        assert_eq!(
            [word(8), word(9), word(10), word(11)],
            [0x0030_0000, 0, 1, 5]
        );

        // The status block shows a connected, open link with a receive time.
        let stat = sides[0].stat(20);
        assert_eq!(
            (stat.len(), stat[STAT_CONNECTED], stat[STAT_OPEN]),
            (STAT_BYTES, 1, 1)
        );
        assert_ne!(&stat[STAT_LAST_RECEIVE..STAT_LAST_RECEIVE + 4], &[0; 4]);
        // And the latency the other side reported.
        sides[0].utils[&7].wire.state().round_trip.reported = 0x123;
        assert_eq!(
            sides[0].stat(20)[STAT_LATENCY..STAT_LATENCY + 4],
            [0x23, 1, 0, 0]
        );

        // Pad input is counted for the levelling as it arrives; the first packet was none.
        assert_eq!(sides[0].utils[&7].wire.state().level.packets, 0);
        sides[1].send(30, &[9, 0, 0, 0, 0, 0, 0, 0, 24]);
        pump_until(&mut sides, &|s| !s[0].links[&20].waiting.is_empty());
        assert_eq!(sides[0].utils[&7].wire.state().level.packets, 1);

        // A packet whose length word is wrong is dropped.
        assert!(!whole_packet(&[9, 0, 1]));
        sides[0].destroy(7);
        assert!(!sides[0].is_link(20));
        drop(sides);
        drop(relay);
    }

    /// The game's packet `n`, as it sends one byte of bulk data: the link packet's length, its
    /// kind and the game packet's length, then the game packet (channel 2, its length) and
    /// padding.
    fn game_packet(n: u8) -> Vec<u8> {
        let mut p = vec![28, 0, 5, 5, 2, 0, 5, 0, n];
        p.resize(28, 0);
        p
    }

    #[test]
    fn the_round_trip_leaves_out_the_time_held_and_smooths() {
        // B's clock is 5000 ahead; 10 ms each way; B holds A's times for 40 ms.
        let (mut a, mut b) = (RoundTrip::default(), RoundTrip::default());
        let exchange = |a: &mut RoundTrip, b: &mut RoundTrip, t: u32, way: u32, hold: u32| {
            b.receive(&a.times(t), t + way + 5000, false);
            a.receive(&b.times(t + way + hold + 5000), t + 2 * way + hold, false);
        };
        // Nothing heard yet: no echo, no measurement.
        b.receive(&a.times(100), 5110, false);
        assert!(b.trips.last.is_empty());
        exchange(&mut a, &mut b, 1000, 10, 40);
        assert_eq!(
            (Vec::from(a.trips.last.clone()), a.average, a.latency()),
            (vec![20], 20, 10)
        );
        // B is told A's figure in A's next times.
        b.receive(&a.times(1070), 6080, false);
        assert_eq!(b.reported, 10);
        // 260 ms after the last one the trip is 60: 260/1024 of the way there, deviation included.
        exchange(&mut a, &mut b, 1250, 30, 10);
        assert_eq!((a.average, a.deviation), (30, 10));
        assert_eq!(a.latency(), 20);
        // After more than a second the smoothing starts again; an unbelievable trip is left out.
        exchange(&mut a, &mut b, 3000, 5, 0);
        assert_eq!((a.average, a.deviation, a.latency()), (10, 0, 5));
        exchange(&mut a, &mut b, 4000, 1300, 0);
        assert_eq!(a.trips.last, [20, 60, 10]);
        // A keep-alive without times changes nothing.
        a.receive(&[], 9000, false);
        assert_eq!(a.trips.last.len(), 3);
        // Read after a stall: not measured here, and not echoed for the other side to measure.
        b.receive(&a.times(9000), 14010, false);
        let before = b.trips.last.len();
        a.receive(&b.times(14010), 9700, true);
        assert_eq!(
            (a.trips.last.len(), a.left_out, a.average),
            (3, (1, 700), 10)
        );
        b.receive(&a.times(9710), 14720, false);
        assert_eq!(b.trips.last.len(), before);
    }

    #[test]
    fn the_input_among_the_games_packets_is_counted_when_the_game_gets_it() {
        let packet = |channel: u8, first: u8| {
            let mut p = vec![28, 0, 5, 8, channel, 0, 8, 0, first];
            p.resize(28, 0);
            p
        };
        let mut l = Link {
            util: 7,
            status: 0,
            room: 0x800,
            sent: 0,
            armed: None,
            sequence: 0,
            // Input, set-up on the same channel, a sync check, input.
            waiting: vec![packet(0, 24), packet(0, 16), packet(3, 24), packet(0, 24)],
            inputs: 0,
        };
        assert!(l.deliver().is_none());
        assert_eq!(l.inputs, 0);
        l.armed = Some(0x0030_0000);
        assert!(l.deliver().is_some());
        assert_eq!(l.inputs, 2);
        assert!(!is_input(&game_packet(1)));
    }

    #[test]
    fn the_other_side_is_told_the_wanted_latency_once_there_is_one() {
        let mut r = RoundTrip::default();
        assert_eq!(r.latency(), 1);
        (r.average, r.deviation) = (30, 5);
        assert_eq!(r.latency(), 18);
        r.wanted = Some(0);
        assert_eq!(r.times(1)[8..], [0, 0]);
    }

    #[test]
    fn the_resend_timer_follows_the_round_trip() {
        let mut r = RoundTrip::default();
        let after = |r: &RoundTrip| r.resend_after(VBLANK).as_millis();
        assert_eq!(after(&r), 33, "two VBlanks at least");
        (r.average, r.deviation) = (70, 5);
        assert_eq!(after(&r), 70 + 4 * 5 + 16);
    }

    #[test]
    fn a_latency_overtaken_by_a_newer_one_is_not_taken() {
        let (mut a, mut b) = (RoundTrip::default(), RoundTrip::default());
        b.average = 80;
        let old = b.times(100);
        b.average = 20;
        a.receive(&b.times(110), 500, false);
        a.receive(&old, 505, false);
        assert_eq!(a.reported, 10);
    }

    #[test]
    fn a_run_of_lost_packets_is_made_up_through_the_relay() {
        // The relay loses the first four data datagrams it is given (the run that ended a race).
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let relay = std::thread::spawn(move || {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut enrolled: [Option<SocketAddr>; 2] = [None, None];
            let mut lost = 0;
            let mut buf = [0u8; 2048];
            for _ in 0..600 {
                let Ok((n, from)) = socket.recv_from(&mut buf) else {
                    return;
                };
                let d = &buf[..n];
                if let Some(rest) = d.strip_prefix(REGISTER) {
                    let mut c = CHALLENGE.to_vec();
                    c.push(rest[0]);
                    c.extend_from_slice(b"12345678");
                    socket.send_to(&c, from).unwrap();
                } else if let Some(rest) = d.strip_prefix(PROOF) {
                    enrolled[(rest[0] - b'0') as usize] = Some(from);
                } else if let Some(role) = enrolled.iter().position(|e| *e == Some(from)) {
                    if d.starts_with(PACKET) && lost < 4 {
                        lost += 1;
                    } else if let Some(to) = enrolled[1 - role] {
                        socket.send_to(d, to).unwrap();
                    }
                }
            }
        });
        let mut sides: Vec<Links> = (0..2)
            .map(|role| {
                let mut l = Links::new(Ipv4Addr::LOCALHOST, false);
                l.route = route(&ses(port, role));
                l
            })
            .collect();
        sides[0].connect(7, 0x101);
        sides[1].connect(9, 0x102);
        let pump = |sides: &mut Vec<Links>, done: &dyn Fn(&Vec<Links>) -> bool| {
            for _ in 0..400 {
                for s in sides.iter_mut() {
                    s.pump(VBLANK);
                }
                if done(sides) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("not reached");
        };
        pump(&mut sides, &|s| {
            s[0].complete(7) != 0 && s[1].complete(9) != 0
        });
        assert!(sides[0].create(20, COMM_REF | 7, 0x800, &0x0010_0000u32.to_le_bytes()));
        assert!(sides[1].create(30, COMM_REF | 9, 0x800, &0x0020_0000u32.to_le_bytes()));
        for n in 1..=6 {
            sides[1].send(30, &game_packet(n));
        }
        pump(&mut sides, &|s| s[0].links[&20].waiting.len() == 6);
        assert_eq!(
            sides[0].links[&20].waiting,
            (1..=6).map(game_packet).collect::<Vec<_>>()
        );
        pump(&mut sides, &|s| {
            s[1].utils[&9].wire.state().reliable.unacked.is_empty()
        });
        drop(sides);
        drop(relay);
    }

    /// A connection whose relay is a socket nobody reads, connected by an answered hello, with
    /// link 20 over it. The relay socket is returned to keep it open.
    fn lone_link() -> (Links, UdpSocket) {
        let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut links = Links::new(Ipv4Addr::LOCALHOST, false);
        links.route = route(&ses(relay.local_addr().unwrap().port(), 0));
        links.connect(7, 0x101);
        links.utils[&7].wire.take(HELLO_ANSWER, false);
        assert!(links.create(20, COMM_REF | 7, 0x800, &[0; 4]));
        (links, relay)
    }

    /// An `O5PK` datagram from the other side: `packets` from sequence `first` on, no times
    /// echoed and nothing acknowledged.
    fn from_other_side(first: u32, packets: &[Vec<u8>]) -> Vec<u8> {
        let head = [PACKET, &first.to_le_bytes()[..], &[0; 4], &[0; TIMES]].concat();
        [head, packets.concat()].concat()
    }

    #[test]
    fn the_round_trips_kept_for_the_report_are_the_last_ones() {
        let mut t = Trips::default();
        t.add(5000);
        (1..=TRIP_SAMPLES as u32).for_each(|trip| t.add(trip));
        assert_eq!(t.last.len(), TRIP_SAMPLES);
        assert_eq!((t.count, t.min, t.max), (TRIP_SAMPLES as u32 + 1, 1, 5000));
        assert_eq!(
            [0, 50, 95, 100].map(|p| t.percentile(p)),
            [1, 2048, 3891, 4096]
        );
        assert_eq!(Trips::default().percentile(50), 0);
    }

    #[test]
    fn an_overtaken_datagram_moves_neither_the_clock_echoed_nor_the_latency() {
        let (mut a, mut b) = (RoundTrip::default(), RoundTrip::default());
        // B sends at its 1000, 1010 and 1020 with latencies 40, 30 and 20; the second arrives
        // last.
        let mut at = |clock: u32, average: i64| {
            b.average = average;
            b.times(clock)
        };
        let sent = [at(1000, 80), at(1010, 60), at(1020, 40)];
        a.receive(&sent[0], 500, false);
        a.receive(&sent[2], 520, false);
        a.receive(&sent[1], 530, false);
        assert_eq!(
            (a.heard, a.newest, a.reported),
            (Some((1020, 520)), Some(1020), 20)
        );
        // A echoes B's newest clock, moved on by the time since it came.
        assert_eq!(a.times(530)[4..8], 1030u32.to_le_bytes());
    }

    #[test]
    fn a_backlog_the_game_does_not_take_fails_the_link_before_it_is_acknowledged() {
        let (mut links, _relay) = lone_link();
        let wire = links.utils[&7].wire.clone();
        assert_eq!(links.stat(20)[STAT_OPEN], 1);
        // The largest bulk chunk the game reads, again and again, and no receive armed.
        let mut chunk = [&[0x04, 0x01, 5, 0xf0, 2, 0, 0xf0, 0][..], &[7; 0xec]].concat();
        chunk.resize(0x104, 0);
        let kept = BACKLOG_MAX / chunk.len();
        for sequence in 1..=kept as u32 + 1 {
            wire.take(&from_other_side(sequence, &[chunk.clone()]), false);
            if sequence % 100 == 0 {
                links.pump(VBLANK);
            }
        }
        {
            let s = wire.state();
            assert!(s.failed.is_some());
            // Everything acknowledged is kept; the one that did not fit is not acknowledged.
            assert_eq!(s.reliable.ack(), kept as u32);
        }
        assert!(wire.closed.load(Relaxed));
        assert_eq!((links.stat(20)[STAT_OPEN], links.complete(7)), (0, 0));
        // Nothing more is taken, and nothing taken is lost.
        wire.take(&from_other_side(kept as u32 + 1, &[chunk.clone()]), false);
        assert_eq!(wire.state().reliable.ack(), kept as u32);
        links.pump(VBLANK);
        assert_eq!(links.links[&20].waiting.len(), kept);
        assert_eq!(links.stat(20)[STAT_CONNECTED], 0);
    }

    #[test]
    fn a_send_queue_the_other_side_does_not_acknowledge_fails_the_link_and_keeps_it() {
        let (mut links, _relay) = lone_link();
        for n in 0..UNACKED_MAX {
            links.send(20, &game_packet(n as u8));
        }
        assert_eq!(links.stat(20)[STAT_OPEN], 1);
        links.send(20, &game_packet(0xff));
        {
            let s = links.utils[&7].wire.state();
            assert!(s.failed.is_some());
            assert_eq!(s.reliable.unacked.len(), UNACKED_MAX);
            assert_eq!(s.reliable.unacked[0], game_packet(0));
        }
        assert_eq!((links.stat(20)[STAT_OPEN], links.complete(7)), (0, 0));
    }

    /// A link packet holding the game packet `game` (its head included).
    fn link_packet(game: &[u8]) -> Vec<u8> {
        let mut p = [&[0, 0, 5, game.len() as u8][..], game].concat();
        let length = (p.len() as u16).to_le_bytes();
        p[..2].copy_from_slice(&length);
        p
    }

    /// Channel 0 carries the set-up messages before the race and the pad samples in it: the
    /// last set-up message and the first sample reach the game's record whole and in order,
    /// and only the sample counts as input.
    #[test]
    fn the_last_set_up_message_and_the_first_pad_sample_reach_the_game_in_order() {
        let (mut links, _relay) = lone_link();
        let wire = links.utils[&7].wire.clone();
        // A set-up message: 20 bytes, its first word the message (12).
        let setup = link_packet(&[&[0, 0, 24, 0][..], &[12, 0, 0, 0], &[0x5a; 16]].concat());
        // The first sample: 24 controls, two in the mask, then their values.
        let sample = link_packet(&[0, 0, 10, 0, 24, 0b11, 0, 0, 0x40, 0x80]);
        wire.take(&from_other_side(1, &[setup.clone(), sample.clone()]), false);
        links.pump(VBLANK);
        let (at, record) = links.arm(20, 0x0030_0000).unwrap();
        assert_eq!(at, 0x0030_0000);
        let body = [setup, sample].concat();
        assert_eq!(
            &record[RECORD_HEADER..RECORD_HEADER + body.len()],
            &body[..]
        );
        assert_eq!(links.links[&20].inputs, 1);
    }

    #[test]
    fn a_packet_the_game_itself_drops_ends_the_link() {
        let (mut links, _relay) = lone_link();
        assert_eq!(links.stat(20)[STAT_OPEN], 1);
        links.refused("pad sample");
        let wire = links.utils[&7].wire.clone();
        assert!(wire
            .state()
            .failed
            .as_deref()
            .unwrap()
            .contains("pad sample"));
        assert!(wire.closed.load(Relaxed));
        assert_eq!((links.stat(20)[STAT_OPEN], links.complete(7)), (0, 0));
    }

    #[test]
    fn a_packet_the_game_could_not_take_ends_the_link_and_nothing_after_it_is_given() {
        // Channel 4 (the game has rings for 0 to 3 only); and what the game would skip without
        // a word, losing an input already acknowledged: an empty game packet, one past its
        // receive block, and a channel 0 packet with no data.
        let mut channel_4 = game_packet(3);
        channel_4[4] = 4;
        let mut empty = game_packet(3);
        empty[3] = 0;
        let long = link_packet(&[2; 0xf1]);
        let no_data = link_packet(&[0, 0, 4, 0]);
        for bad in [channel_4, empty, long, no_data] {
            let (mut links, _relay) = lone_link();
            let wire = links.utils[&7].wire.clone();
            wire.take(&from_other_side(1, &[game_packet(1)]), false);
            wire.take(
                &from_other_side(2, &[game_packet(2), bad.clone(), game_packet(4)]),
                false,
            );
            {
                let s = wire.state();
                assert_eq!(s.rejected, 1, "{bad:?}");
                assert!(s.failed.is_some(), "{bad:?}");
            }
            assert!(wire.closed.load(Relaxed), "{bad:?}");
            // Only what came before the datagram that held it reaches the game, and the game
            // is told the link is gone.
            links.pump(VBLANK);
            assert_eq!(links.links[&20].waiting, [game_packet(1)], "{bad:?}");
            assert_eq!(links.stat(20)[STAT_CONNECTED], 0, "{bad:?}");
        }
    }
}

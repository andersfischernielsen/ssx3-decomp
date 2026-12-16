//! Delivery of every one of the game's packets, once and in order, over datagrams that may be
//! lost, repeated or reordered.
//!
//! Each `O5PK` datagram carries all the packets the other side has not acknowledged, so a lost
//! one costs nothing as long as a later one arrives before its input is needed. Sequences start
//! at 1; the acknowledgement is the last sequence received in order.
//!
//! `O5PK` + first sequence + acknowledgement (little-endian words) + times
//! ([`crate::link`]'s) + the packets, one after the other: each starts with its own length.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

pub const PACKET: &[u8; 4] = b"O5PK";
/// The first sequence and the acknowledgement.
const HEADER: usize = 8;

/// At most this many packets, the oldest, are sent again and again.
const CARRIED_MAX: usize = 64;
/// They share datagrams up to this size, which every path takes whole. A larger packet goes alone.
const DATAGRAM_MAX: usize = 1200;
/// What is not acknowledged is repeated this often, to the nearest VBlank.
const REPEAT_EVERY: Duration = Duration::from_millis(25);
/// Packets kept until acknowledged: several seconds of the game's packets at 120 a second. A
/// link whose other side has acknowledged none of this many is one the game has already given
/// up on; it fails rather than forget one ([`Reliable::push`]).
pub const UNACKED_MAX: usize = 1024;
/// Packets held because an earlier one is missing: as many as the other side carries in a few
/// datagrams, and room is always made for the earlier ones ([`Reliable::hold`]).
const HELD_MAX: usize = 512;

/// [`Reliable::push`]: [`UNACKED_MAX`] packets already wait for the other side.
#[derive(Debug, PartialEq)]
pub struct Full;

/// Why [`Reliable::receive`] gave the game nothing.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// The datagram is not whole.
    NotWhole,
    /// The packets now in order would not fit the room the game has left. None of them is
    /// acknowledged.
    NoRoom,
}

pub struct Reliable {
    next_out: u32,
    /// Not yet acknowledged, oldest first; the last one is `next_out - 1`.
    pub unacked: VecDeque<Vec<u8>>,
    /// The last sequence a datagram has carried. Under a backlog the newest queued packets
    /// have not gone out, and no acknowledgement can be for them.
    sent_through: u32,
    /// When [`Reliable::datagrams`] was last made, which carries all of them.
    carried: Option<Instant>,
    next_in: u32,
    /// Arrived ahead of a missing packet.
    held: BTreeMap<u32, Vec<u8>>,
    /// Packets have arrived since the last acknowledgement went out.
    pub owe_ack: bool,
    /// Packets sent again by the timer, not counting the steady repeats.
    pub resent: u32,
}

impl Reliable {
    pub fn new() -> Reliable {
        Reliable {
            next_out: 1,
            unacked: VecDeque::new(),
            sent_through: 0,
            carried: None,
            next_in: 1,
            held: BTreeMap::new(),
            owe_ack: false,
            resent: 0,
        }
    }

    /// The last sequence received in order.
    pub fn ack(&self) -> u32 {
        self.next_in - 1
    }

    /// Takes one of the game's packets, to go out with the next [`Reliable::datagrams`]. With
    /// [`UNACKED_MAX`] already waiting it takes nothing and drops nothing: the link is to fail.
    pub fn push(&mut self, packet: &[u8]) -> Result<(), Full> {
        if self.unacked.len() >= UNACKED_MAX {
            return Err(Full);
        }
        self.unacked.push_back(packet.to_vec());
        self.next_out += 1;
        Ok(())
    }

    /// Everything not acknowledged, as datagrams: one, unless the packets are large.
    pub fn datagrams(&mut self, times: &[u8], now: Instant) -> Vec<Vec<u8>> {
        self.carried = Some(now);
        self.owe_ack = false;
        let ack = self.ack().to_le_bytes();
        let mut out: Vec<Vec<u8>> = Vec::new();
        let first = self.next_out - self.unacked.len() as u32;
        let carried = self.unacked.len().min(CARRIED_MAX) as u32;
        self.sent_through = self.sent_through.max(first + carried - 1);
        for (sequence, packet) in (first..).zip(self.unacked.iter().take(CARRIED_MAX)) {
            match out.last_mut() {
                Some(d) if d.len() + packet.len() <= DATAGRAM_MAX => d.extend_from_slice(packet),
                _ => {
                    let sequence = sequence.to_le_bytes();
                    out.push([PACKET, &sequence[..], &ack, times, packet].concat());
                }
            }
        }
        out
    }

    /// At a VBlank: is it time to send what is not acknowledged again? Either the steady repeat
    /// is due, or nothing sent in the last `resend_after` has brought an answer.
    pub fn due(&mut self, now: Instant, vblank: Duration, resend_after: Duration) -> bool {
        let Some(carried) = self.carried.filter(|_| !self.unacked.is_empty()) else {
            return false;
        };
        let since = now.saturating_duration_since(carried);
        let vblanks = (REPEAT_EVERY.as_secs_f64() / vblank.as_secs_f64()).round();
        if since + vblank / 2 >= vblank * vblanks.max(1.0) as u32 {
            return true;
        }
        let late = since >= resend_after;
        if late {
            self.resent += self.unacked.len().min(CARRIED_MAX) as u32;
        }
        late
    }

    /// The other side has everything up to `ack`. An acknowledgement past the last packet a
    /// datagram has carried (one the other side cannot have) is not believed and changes
    /// nothing.
    pub fn acknowledge(&mut self, ack: u32) {
        if ack > self.sent_through {
            return;
        }
        while !self.unacked.is_empty() && self.next_out - self.unacked.len() as u32 <= ack {
            self.unacked.pop_front();
        }
    }

    /// What follows `O5PK` in a datagram, with `times` bytes of times, when the game has room
    /// for `room` more bytes of packets: those times, and the packets the game can now have, in
    /// order. They are acknowledged only once taken: with too little room none is
    /// ([`Refused::NoRoom`]).
    pub fn receive<'a>(
        &mut self,
        body: &'a [u8],
        times: usize,
        room: usize,
    ) -> Result<(&'a [u8], Vec<Vec<u8>>), Refused> {
        let whole = || -> Option<_> {
            let (header, rest) = body.split_at_checked(HEADER)?;
            let (times, packets) = rest.split_at_checked(times)?;
            Some((header, times, split(packets)?))
        };
        let (header, times, packets) = whole().ok_or(Refused::NotWhole)?;
        let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        self.acknowledge(word(4));
        self.owe_ack = true;
        for (sequence, packet) in (word(0)..=u32::MAX).zip(packets) {
            self.hold(sequence, packet);
        }
        let (mut due, mut bytes) = (0, 0);
        while let Some(packet) = self.held.get(&(self.next_in + due)) {
            bytes += packet.len();
            due += 1;
        }
        if bytes > room {
            return Err(Refused::NoRoom);
        }
        let mut ready = Vec::new();
        for _ in 0..due {
            ready.extend(self.held.remove(&self.next_in));
            self.next_in += 1;
        }
        Ok((times, ready))
    }

    /// Keeps a packet that has not been handed on, until the ones before it are in. At
    /// [`HELD_MAX`] the one furthest ahead makes way for an earlier one (it is not acknowledged,
    /// so it comes again), so the packet the others wait for always has room.
    fn hold(&mut self, sequence: u32, packet: &[u8]) {
        if sequence < self.next_in || self.held.contains_key(&sequence) {
            return;
        }
        if self.held.len() >= HELD_MAX {
            match self.held.last_key_value() {
                Some((&last, _)) if sequence < last => drop(self.held.pop_last()),
                _ => return,
            }
        }
        self.held.insert(sequence, packet.to_vec());
    }
}

/// The packets one after the other in `bytes`; a packet's first two bytes are its own length.
/// `None` when they do not fill it exactly.
fn split(mut bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let length = u16::from_le_bytes([bytes[0], *bytes.get(1)?]) as usize;
        let (packet, rest) = bytes.split_at_checked(length).filter(|_| length >= 2)?;
        out.push(packet);
        bytes = rest;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V60: Duration = Duration::from_micros(16_683);
    const V120: Duration = Duration::from_micros(8_341);
    const TIMES: [u8; 2] = [7, 7];

    /// The game's packet `n`: its own length, then `n`.
    fn game_packet(n: u8) -> Vec<u8> {
        vec![3, 0, n]
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// One packet from the game, and the datagram that goes out with it.
    fn send(r: &mut Reliable, n: u8, now: Instant) -> Vec<u8> {
        r.push(&game_packet(n)).unwrap();
        let [d] = r.datagrams(&TIMES, now).try_into().unwrap();
        d
    }

    fn receive(r: &mut Reliable, datagram: &[u8]) -> Vec<Vec<u8>> {
        assert_eq!(&datagram[..4], PACKET);
        let (times, packets) = r.receive(&datagram[4..], TIMES.len(), usize::MAX).unwrap();
        assert_eq!(times, TIMES);
        packets
    }

    #[test]
    fn the_next_datagram_makes_up_for_lost_ones() {
        let now = Instant::now();
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        let sent: Vec<_> = (1..=6).map(|n| send(&mut a, n, now)).collect();
        // First sequence 1, nothing acknowledged, the times, then packets 1 and 2.
        assert_eq!(
            sent[1],
            [
                PACKET,
                &[1, 0, 0, 0, 0, 0, 0, 0, 7, 7, 3, 0, 1, 3, 0, 2][..]
            ]
            .concat()
        );
        assert_eq!(receive(&mut b, &sent[0]), [game_packet(1)]);
        // 2, 3 and 4 are lost; 5 brings them all, once; 6 overtaken by itself, then 2 late.
        assert_eq!(receive(&mut b, &sent[4]), [2, 3, 4, 5].map(game_packet));
        assert_eq!(receive(&mut b, &sent[5]), [game_packet(6)]);
        assert!(receive(&mut b, &sent[5]).is_empty());
        assert!(receive(&mut b, &sent[1]).is_empty());
        assert!(b.owe_ack);
        // B's own packet carries the acknowledgement; A then has nothing left to repeat.
        let reply = send(&mut b, 9, now);
        assert!(!b.owe_ack);
        assert_eq!(receive(&mut a, &reply), [game_packet(9)]);
        assert!(a.unacked.is_empty());
        assert!(!a.due(now + ms(1000), V60, ms(1)));
    }

    #[test]
    fn a_datagram_starts_with_the_oldest_packet_not_acknowledged() {
        let now = Instant::now();
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        let first = send(&mut a, 1, now);
        receive(&mut b, &first);
        a.acknowledge(b.ack());
        send(&mut a, 2, now);
        let third = send(&mut a, 3, now);
        assert_eq!(third[4..8], [2, 0, 0, 0]);
        assert_eq!(receive(&mut b, &third), [2, 3].map(game_packet));
        // A gap that no datagram fills is held back until one does.
        let mut c = Reliable::new();
        assert!(receive(&mut c, &third).is_empty());
        assert_eq!(receive(&mut c, &first), [1, 2, 3].map(game_packet));
    }

    #[test]
    fn large_packets_take_several_datagrams_and_old_ones_go_first() {
        let now = Instant::now();
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        let large = |n: u8| [&700u16.to_le_bytes()[..], &[n; 698]].concat();
        (1..=3).for_each(|n| a.push(&large(n)).unwrap());
        let sent = a.datagrams(&TIMES, now);
        assert_eq!(sent.len(), 3);
        assert!(sent.iter().all(|d| d.len() <= DATAGRAM_MAX));
        // They need not arrive in order.
        assert!(receive(&mut b, &sent[2]).is_empty());
        assert_eq!(receive(&mut b, &sent[0]), [large(1)]);
        assert_eq!(receive(&mut b, &sent[1]), [2, 3].map(large));

        let mut a = Reliable::new();
        (0..CARRIED_MAX + 5).for_each(|n| a.push(&game_packet(n as u8)).unwrap());
        let sent = a.datagrams(&TIMES, now);
        let mut b = Reliable::new();
        assert_eq!(receive(&mut b, &sent[0]).len(), CARRIED_MAX);
    }

    #[test]
    fn repeats_every_vblank_at_60_hz_and_every_third_at_120() {
        let t = Instant::now();
        let mut r = Reliable::new();
        assert!(!r.due(t, V60, ms(1)), "nothing to repeat");
        send(&mut r, 1, t);
        let never = ms(10_000);
        assert!(!r.due(t + ms(3), V60, never));
        assert!(r.due(t + V60, V60, never));
        for (vblanks, due) in [(1, false), (2, false), (3, true), (4, true)] {
            assert_eq!(r.due(t + V120 * vblanks, V120, never), due, "{vblanks}");
        }
        assert_eq!(r.resent, 0);
    }

    #[test]
    fn the_timer_sends_again_only_what_no_newer_datagram_carried() {
        let t = Instant::now();
        let mut r = Reliable::new();
        send(&mut r, 1, t);
        send(&mut r, 2, t + ms(10));
        // 18 ms after the first packet, but 8 ms after the datagram that repeated it.
        assert!(!r.due(t + ms(18), V120, ms(17)));
        assert_eq!(r.resent, 0);
        assert!(r.due(t + ms(27), V120, ms(17)));
        assert_eq!(r.resent, 2);
        r.acknowledge(2);
        assert!(!r.due(t + ms(99), V120, ms(17)));
    }

    #[test]
    fn a_datagram_that_is_not_whole_is_ignored() {
        let mut r = Reliable::new();
        let head = [1, 0, 0, 0, 0, 0, 0, 0, 7, 7];
        for packets in [
            &[][..],
            &[3],
            &[3, 0],
            &[1, 0],
            &[3, 0, 5, 9],
            &[3, 0, 5, 4, 0, 1],
        ] {
            assert_eq!(
                r.receive(&[&head, packets].concat(), 2, usize::MAX),
                Err(Refused::NotWhole),
                "{packets:?}"
            );
        }
        assert_eq!(r.receive(&head[..7], 2, 0), Err(Refused::NotWhole));
        assert_eq!(r.receive(&head[..9], 2, 0), Err(Refused::NotWhole));
        assert!(!r.owe_ack);
        assert_eq!(r.ack(), 0);
    }

    /// A datagram of packets from `first` on, acknowledging nothing.
    fn datagram(first: u32, packets: &[Vec<u8>]) -> Vec<u8> {
        let head = [PACKET, &first.to_le_bytes()[..], &[0; 4], &TIMES].concat();
        [head, packets.concat()].concat()
    }

    #[test]
    fn a_gap_is_made_up_with_the_held_packets_at_their_limit() {
        let mut r = Reliable::new();
        // 1 is lost; 2 on fill the held packets, and more beyond them do not fit.
        for n in 2..=HELD_MAX as u32 + 1 {
            assert!(receive(&mut r, &datagram(n, &[game_packet(n as u8)])).is_empty());
        }
        assert_eq!(r.held.len(), HELD_MAX);
        let beyond = HELD_MAX as u32 + 5;
        assert!(receive(&mut r, &datagram(beyond, &[game_packet(0)])).is_empty());
        assert!(!r.held.contains_key(&beyond));
        // 1 still has room, in place of the one furthest ahead (not acknowledged, so it comes
        // again), and brings the others with it.
        let ready = receive(&mut r, &datagram(1, &[game_packet(1)]));
        assert_eq!(ready.len(), HELD_MAX);
        assert_eq!(ready[..3], [1, 2, 3].map(game_packet));
        assert_eq!(r.ack(), HELD_MAX as u32);
        assert!(r.held.is_empty());
        // An earlier packet arriving at the limit takes the place of the furthest ahead.
        let next = r.ack() + 1;
        for n in next + 1..=next + HELD_MAX as u32 {
            receive(&mut r, &datagram(n, &[game_packet(0)]));
        }
        receive(&mut r, &datagram(next, &[game_packet(7), game_packet(8)]));
        assert_eq!(r.ack(), next + HELD_MAX as u32 - 1);
    }

    #[test]
    fn an_acknowledgement_past_what_was_sent_is_not_believed() {
        let now = Instant::now();
        let (mut a, mut b) = (Reliable::new(), Reliable::new());
        send(&mut a, 1, now);
        send(&mut a, 2, now);
        a.acknowledge(5);
        assert_eq!(a.unacked.len(), 2);
        // Nor when it comes in a datagram.
        let mut forged = send(&mut b, 9, now);
        forged[8..12].copy_from_slice(&3u32.to_le_bytes());
        receive(&mut a, &forged);
        assert_eq!(a.unacked.len(), 2);
        a.acknowledge(1);
        assert_eq!(a.unacked, [game_packet(2)]);
        a.acknowledge(2);
        assert!(a.unacked.is_empty());
    }

    #[test]
    fn under_a_backlog_an_acknowledgement_cannot_retire_what_has_not_gone_out() {
        let mut r = Reliable::new();
        let queued = CARRIED_MAX as u32 + 20;
        for n in 0..queued {
            r.push(&game_packet(n as u8)).unwrap();
        }
        // Nothing has gone out yet.
        r.acknowledge(1);
        assert_eq!(r.unacked.len(), queued as usize);
        // A datagram carries the oldest CARRIED_MAX; past them is still not believed.
        r.datagrams(&TIMES, Instant::now());
        r.acknowledge(CARRIED_MAX as u32 + 1);
        assert_eq!(r.unacked.len(), queued as usize);
        r.acknowledge(CARRIED_MAX as u32);
        assert_eq!(r.unacked.len(), 20);
        assert_eq!(r.unacked[0], game_packet(CARRIED_MAX as u8));
        // The next datagram carries the rest, which can then be acknowledged.
        r.datagrams(&TIMES, Instant::now());
        r.acknowledge(queued);
        assert!(r.unacked.is_empty());
    }

    #[test]
    fn a_full_send_queue_refuses_more_and_keeps_what_it_has() {
        let mut r = Reliable::new();
        for n in 0..UNACKED_MAX {
            r.push(&game_packet(n as u8)).unwrap();
        }
        assert_eq!(r.push(&game_packet(1)), Err(Full));
        assert_eq!(r.unacked.len(), UNACKED_MAX);
        assert_eq!(r.unacked[0], game_packet(0));
        // The oldest still goes out first, as sequence 1.
        let sent = r.datagrams(&TIMES, Instant::now());
        assert_eq!(sent[0][4..8], [1, 0, 0, 0]);
        r.acknowledge(1);
        assert_eq!(r.push(&game_packet(2)), Ok(()));
    }

    #[test]
    fn packets_the_game_has_no_room_for_are_not_acknowledged() {
        let mut r = Reliable::new();
        let d = datagram(1, &[game_packet(1), game_packet(2)]);
        assert_eq!(r.receive(&d[4..], TIMES.len(), 5), Err(Refused::NoRoom));
        assert_eq!(r.ack(), 0);
        // With room they come, in order, once.
        let (_, ready) = r.receive(&d[4..], TIMES.len(), 6).unwrap();
        assert_eq!(ready, [1, 2].map(game_packet));
        assert_eq!(r.ack(), 2);
    }
}

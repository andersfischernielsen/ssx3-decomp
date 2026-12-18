//! What one of the other side's packets must look like before the game is given it.
//!
//! The race link hands the game the packets the other side's game sent, and the game copies
//! each into a fixed buffer before it looks at it, trusting the lengths inside. A packet the
//! other side's game could not have sent is dropped here instead ([`check`]), so a broken or
//! hostile peer cannot make the game copy past one of those buffers.
//!
//! A packet as the game builds it (`cGameComm_SendPacket` or `cSetupMan_SendPacket`, then
//! `cDSockChannel_Send` and `NetGameLinkSend`):
//!
//! | bytes | what |
//! | ----- | ---- |
//! | 0-1 | the packet's length (the link's packet) |
//! | 2 | its kind: 5 for the game's own packets |
//! | 3 | the length of the game packet that follows |
//! | 4- | the game packet: a channel (0-3), 0, its length with these 4 bytes, then its data |
//! | rest | padding |
//!
//! Channel 0 carries the pad samples during a race (`InputSync`) and the set-up messages
//! before it (`cSetupMan`, whose header has a 0 there); 1 chat lines, 2 bulk data, 3 the
//! control packets (pause, quit, sync check).
//!
//! Only what the game relies on without checking is checked, and what it would drop without a
//! word: an empty game packet or one longer than its receive block, and a channel 0 packet with
//! no data (read as no packet at all), would each lose an input the link has already
//! acknowledged. A packet of another kind is left to the game (its own error). What depends on
//! the reader is checked where the game reads it, as
//! only the reader knows it (`ssx3-game`; the link then ends, `ssx3_core::refused`): the room
//! each pop has (a bulk chunk's shrinks to what is left; a set-up message on channel 0 has 20
//! bytes, a pad sample 28) and the pad sample's shape (control count, mask, values).

/// The link packet's head: length, kind, game packet length. The game packet starts after it
/// (`PACKET_PAYLOAD`, `crates/ssx3-game-mem/src/memstd.rs:1640`).
const LINK_HEAD: usize = 4;
/// The most a link packet may hold: `cDSockChannel_Recv` has `NetGameLinkRecv` copy the whole
/// packet, as long as its length word says, into this much of its stack
/// (`crates/ssx3-game-mem/src/memstd.rs:1698-1700`; the copy is `NetGameLink_PeekPacket`,
/// `crates/ssx3-game/src/game/dirtysock/lobbyapi.rs:890-901`).
const LINK_PACKET_MAX: usize = 0x170;
/// The kind of the game's own packets; `cDSockChannel_Recv` treats any other as an error of
/// its own (`crates/ssx3-game-mem/src/memstd.rs:1704-1707`).
const KIND_GAME: u8 = 5;
/// The longest game packet `cDSockChannel_Recv` copies (longer ones it drops,
/// `crates/ssx3-game-mem/src/memstd.rs:1708-1711`): the receive block the game passes it, from
/// `cGameComm_AllocPacket` (`crates/ssx3-game/src/game/dirtysock/gamecomm.rs:3988`, the length
/// at `:3346`; `cSetupMan_AllocPacket`'s is the same,
/// `crates/ssx3-game/src/game/dirtysock/tagsunk.rs:3405-3413`).
const GAME_PACKET_MAX: usize = 0xf0;
/// The game packet's head: channel, 0, length. `cGameComm_PopPacket` copies the length less
/// this from after it (`crates/ssx3-game/src/game/dirtysock/gamecomm.rs:3181-3186`), as does
/// `cSetupMan_PopPacket` (`crates/ssx3-game/src/game/dirtysock/tagsunk.rs:7576-7580`).
const GAME_HEAD: usize = 4;
/// The channels: `cGameComm_ReceivePackets` files a packet in the ring its first byte names,
/// unchecked (`crates/ssx3-game/src/game/dirtysock/gamecomm.rs:3274-3276`), and there are four
/// (`cGameComm`'s constructor, `crates/ssx3-game/src/game/dirtysock/gamecomm.rs:1980-2010`).
const CHANNELS: usize = 4;
/// The most data each channel's reader takes: the largest room of the buffers each channel is
/// read into (the reader checks its own room as it copies):
/// - 0: the compressed sample of `InputSync_Update`
///   (`crates/ssx3-game/src/game/main/gamestate.rs:4107-4114`, cleared at `:4141-4144`); the
///   set-up messages read from the same channel are 0x14 bytes (`cSetupMan_SendPacket`'s
///   callers, e.g. `crates/ssx3-game/src/game/dirtysock/tagsunk.rs:13012-13014`);
/// - 1: the chat line of `OVScreenFinalStandings_RecvChatMessage` through
///   `cGameComm_RecvGamePacket` (`crates/ssx3-game/src/game/fe/ovstatemap.rs:1906-1909`,
///   `crates/ssx3-game/src/game/dirtysock/gamecomm.rs:3960-3971`);
/// - 2: a chunk of `cGameComm_RecvBulkData`
///   (`crates/ssx3-game/src/game/dirtysock/gamecomm.rs:4057`, `:4103-4111`);
/// - 3: a control packet of `cGameComm_ProcessControlPackets`
///   (`crates/ssx3-game/src/game/dirtysock/gamecomm.rs:3922-3926`).
const CHANNEL_DATA_MAX: [usize; CHANNELS] = [0x1c, 0x41, 0xec, 0xc];

/// Which of the game's expectations a packet breaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Reject {
    /// No bytes at all.
    Empty,
    /// Shorter than its head, or than its own length says.
    Truncated,
    /// Its length word says less than the bytes it came with.
    Length,
    /// Longer than the game copies a packet into.
    TooLong,
    /// The game packet runs past the link packet, or past the length it was received with.
    Nested,
    /// A channel the game has no ring for.
    Channel,
    /// More data than the channel's reader has room for.
    Overflow,
    /// A game packet the game skips without a word: empty, or longer than its receive block.
    Skipped,
    /// A channel 0 packet with no data, which the game reads as no packet at all.
    NoData,
}

/// Whether the game can be given `bytes`, one link packet (its first two bytes its length).
pub(crate) fn check(bytes: &[u8]) -> Result<(), Reject> {
    if bytes.is_empty() {
        return Err(Reject::Empty);
    }
    let Some(head) = bytes.first_chunk::<LINK_HEAD>() else {
        return Err(Reject::Truncated);
    };
    let length = u16::from_le_bytes([head[0], head[1]]) as usize;
    if length > bytes.len() || length < LINK_HEAD {
        return Err(Reject::Truncated);
    }
    if length < bytes.len() {
        return Err(Reject::Length);
    }
    if length > LINK_PACKET_MAX {
        return Err(Reject::TooLong);
    }
    let (kind, game_length) = (head[2], head[3] as usize);
    if kind != KIND_GAME {
        // The game sets its packet error and reads no further.
        return Ok(());
    }
    if game_length == 0 || game_length > GAME_PACKET_MAX {
        return Err(Reject::Skipped);
    }
    let game = bytes
        .get(LINK_HEAD..LINK_HEAD + game_length)
        .ok_or(Reject::Nested)?;
    let Some(&[channel, _, low, high]) = game.first_chunk::<GAME_HEAD>() else {
        return Err(Reject::Truncated);
    };
    let length = u16::from_le_bytes([low, high]) as usize;
    if length < GAME_HEAD {
        return Err(Reject::Truncated);
    }
    if length > game_length {
        return Err(Reject::Nested);
    }
    let room = *CHANNEL_DATA_MAX
        .get(channel as usize)
        .ok_or(Reject::Channel)?;
    if channel == 0 && length == GAME_HEAD {
        return Err(Reject::NoData);
    }
    if length - GAME_HEAD > room {
        return Err(Reject::Overflow);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A packet as the game sends `data` on `channel`: the game packet, then the link packet
    /// around it with `NetGameLinkSend`'s length (`(game length + 0x17) & 0x7ffc`).
    fn sent(channel: u8, data: &[u8]) -> Vec<u8> {
        let game_length = (data.len() + GAME_HEAD) as u16;
        let game = [&[channel, 0][..], &game_length.to_le_bytes(), data].concat();
        let length = (game.len() + 0x17) & 0x7ffc;
        let mut p = [
            &(length as u16).to_le_bytes()[..],
            &[KIND_GAME, game.len() as u8],
            &game,
        ]
        .concat();
        p.resize(length, 0);
        p
    }

    /// `p` with its length word made to match its length.
    fn sized(mut p: Vec<u8>) -> Vec<u8> {
        let length = (p.len() as u16).to_le_bytes();
        p[..2].copy_from_slice(&length);
        p
    }

    #[test]
    fn what_the_game_sends_passes() {
        // A pad sample: 24 controls, two of them pressed.
        assert_eq!(check(&sent(0, &[24, 0b11, 0, 0, 255, 128])), Ok(()));
        // The neutral sample.
        assert_eq!(check(&sent(0, &[24, 0, 0, 0])), Ok(()));
        // A set-up message on the same channel: a type word (here 0xf8, no pad sample's
        // control count) and 16 more bytes.
        let mut setup = vec![0xf8, 0, 0, 0];
        setup.resize(0x14, 0xff);
        assert_eq!(check(&sent(0, &setup)), Ok(()));
        // A chat line, a bulk chunk and a control packet at their largest.
        assert_eq!(check(&sent(1, &[b'a'; 0x41])), Ok(()));
        assert_eq!(check(&sent(2, &[7; 0xec])), Ok(()));
        assert_eq!(check(&sent(3, &[1; 0xc])), Ok(()));
        // The packets the race link's own tests send.
        for p in [
            vec![5u8, 0, 0xaa, 0xbb, 0xcc],
            vec![9, 0, 0, 0, 0, 0, 0, 0, 24],
            sized([&[0, 0, 5, 8, 0, 0, 8, 0, 24][..], &[0; 19]].concat()),
            sized([&[0, 0, 5, 8, 3, 0, 8, 0, 24][..], &[0; 19]].concat()),
        ] {
            assert_eq!(check(&p), Ok(()), "{p:?}");
        }
    }

    #[test]
    fn an_empty_or_truncated_packet_is_refused() {
        assert_eq!(check(&[]), Err(Reject::Empty));
        assert_eq!(check(&[3, 0, 1]), Err(Reject::Truncated));
        let p = sent(3, &[1; 0xc]);
        assert_eq!(check(&p[..p.len() - 1]), Err(Reject::Truncated));
        // Its length word says less than it brings, or less than its head.
        assert_eq!(check(&[&p[..], &[0]].concat()), Err(Reject::Length));
        assert_eq!(check(&[2, 0, KIND_GAME, 0]), Err(Reject::Truncated));
        // The game packet's head is cut short.
        assert_eq!(
            check(&sized(vec![0, 0, KIND_GAME, 3, 0, 0, 4])),
            Err(Reject::Truncated)
        );
        // Its length is less than its head (the game would copy a negative length).
        assert_eq!(
            check(&sized(vec![0, 0, KIND_GAME, 4, 0, 0, 3, 0])),
            Err(Reject::Truncated)
        );
    }

    #[test]
    fn a_nested_length_past_the_outer_one_is_refused() {
        // The game packet's length runs past the link packet.
        let mut p = sent(2, &[7; 8]);
        p[3] = (p.len() - LINK_HEAD + 1) as u8;
        assert_eq!(check(&p), Err(Reject::Nested));
        // The channel packet's runs past the length it was received with.
        let mut p = sent(2, &[7; 8]);
        p[6] += 1;
        assert_eq!(check(&p), Err(Reject::Nested));
    }

    #[test]
    fn a_channel_out_of_range_is_refused() {
        assert_eq!(check(&sent(3, &[0; 4])), Ok(()));
        assert_eq!(check(&sent(CHANNELS as u8, &[0; 4])), Err(Reject::Channel));
        assert_eq!(check(&sent(0xff, &[0; 4])), Err(Reject::Channel));
    }

    #[test]
    fn more_data_than_the_channels_reader_takes_is_refused() {
        for (channel, room) in CHANNEL_DATA_MAX.into_iter().enumerate() {
            assert_eq!(check(&sent(channel as u8, &vec![1; room])), Ok(()));
            // A bulk chunk any longer is past the receive block, which the game would skip.
            let past = if room + 1 + GAME_HEAD > GAME_PACKET_MAX {
                Err(Reject::Skipped)
            } else {
                Err(Reject::Overflow)
            };
            assert_eq!(
                check(&sent(channel as u8, &vec![1; room + 1])),
                past,
                "channel {channel}"
            );
        }
        // A pad sample of 25 values does not fit the sample's buffer.
        assert_eq!(check(&sent(0, &[24; 4 + 25])), Err(Reject::Overflow));
    }

    #[test]
    fn the_largest_packet_is_taken_and_one_byte_more_is_not() {
        let mut p = sent(2, &[7; 0xec]);
        p.resize(LINK_PACKET_MAX, 0);
        assert_eq!(check(&sized(p.clone())), Ok(()));
        p.push(0);
        assert_eq!(check(&sized(p)), Err(Reject::TooLong));
        // The same holds for a packet the game does not read further.
        let p = sized(vec![0; LINK_PACKET_MAX + 1]);
        assert_eq!(check(&p), Err(Reject::TooLong));
    }

    #[test]
    fn a_packet_of_another_kind_is_left_to_the_game() {
        // The game sets its packet error and reads no further, so nothing further is checked.
        assert_eq!(
            check(&sized(vec![0, 0, 6, 0xff, 0xff, 0xff, 0xff, 0xff])),
            Ok(())
        );
    }

    #[test]
    fn a_game_packet_the_game_would_skip_is_refused() {
        // Empty, and one byte past the receive block: the game would go on to the next packet
        // as if this one never came.
        assert_eq!(
            check(&sized(vec![0, 0, KIND_GAME, 0, 9])),
            Err(Reject::Skipped)
        );
        let mut p = sized(vec![0; LINK_HEAD + GAME_PACKET_MAX + 1]);
        p[2..4].copy_from_slice(&[KIND_GAME, GAME_PACKET_MAX as u8 + 1]);
        assert_eq!(check(&p), Err(Reject::Skipped));
        // At the receive block it is read.
        let mut p = sent(2, &[7; GAME_PACKET_MAX - GAME_HEAD]);
        assert_eq!(p[3] as usize, GAME_PACKET_MAX);
        assert_eq!(check(&p), Ok(()));
        p[3] += 1;
        assert_eq!(check(&p), Err(Reject::Skipped));
    }

    #[test]
    fn a_channel_0_packet_with_no_data_is_refused() {
        // The game reads it as an empty queue, so a pad sample would be lost.
        assert_eq!(check(&sent(0, &[])), Err(Reject::NoData));
        // The smallest sample and an empty packet on another channel are read.
        assert_eq!(check(&sent(0, &[0, 0, 0, 0])), Ok(()));
        assert_eq!(check(&sent(3, &[])), Ok(()));
    }
}

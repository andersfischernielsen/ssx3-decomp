//! The session (`+ses`) that pairs this game for a race, read once and checked before the game
//! sees it: the race link's relay route, and the race setup the game starts from.
//!
//! The game finds a field (`TagFieldFind`) at the first `=` or `:` whose name, compared in
//! either case, starts the text or follows a space or control character, and stops reading at
//! the first NUL. So a name in another case is the same field to it, and a `NAME=value` after
//! a space inside another field's value is a field of its own, found before any later line.
//! This reads a session one field per line, each name in capitals, and refuses one the game
//! could read differently (a field named twice in any case, a name in lower case, another
//! separator, a field inside a value, text past a NUL), as well as one whose setup the game
//! could not index: what this reads is what the game reads.

use crate::link::{Route, TOKEN_BYTES};
use crate::MESSAGE_HEADER;

/// The game's event ids (`P1`, kept at 0x535c08): 0 to 16, 14 to 16 the backcountry.
const COURSES: u32 = 17;
/// The race kinds the game's session start tells apart (`P2`, 0 to 3; `LobbyMan`'s `+ses`
/// handling from 0x25a478).
const KINDS: u32 = 4;

/// A session the game can start a race from.
#[derive(Debug)]
pub(crate) struct Session {
    pub route: Route,
}

impl Session {
    pub(crate) fn parse(message: &[u8]) -> Result<Session, &'static str> {
        let fields = fields(message)?;
        let get = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        // Absent or empty: the game keeps its own (a challenge's agreed course).
        let in_range = |key: &str, limit: u32| {
            get(key).is_none_or(|v| v.is_empty() || number(v).is_some_and(|n| n < limit))
        };
        if !in_range("P1", COURSES) {
            return Err("course");
        }
        if !in_range("P2", KINDS) {
            return Err("kind");
        }
        let port = get("RLYPORT")
            .and_then(number)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0);
        let role = match get("RLYROLE") {
            Some("0") => Some(b'0'),
            Some("1") => Some(b'1'),
            _ => None,
        };
        let token = get("RLYTOK").filter(|t| {
            t.len() == TOKEN_BYTES && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        match (port, role, token) {
            (Some(port), Some(role), Some(token)) => Ok(Session {
                route: Route::new(port, role, token.to_string()),
            }),
            _ => Err("no relay route"),
        }
    }
}

/// Every field of a message, in order, or why the game might read the message otherwise.
fn fields(message: &[u8]) -> Result<Vec<(&str, &str)>, &'static str> {
    let body = message.get(MESSAGE_HEADER..).ok_or("short")?;
    let body = body.strip_suffix(&[0]).unwrap_or(body);
    let text = std::str::from_utf8(body).map_err(|_| "not text")?;
    let mut fields: Vec<(&str, &str)> = Vec::new();
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        if line.bytes().any(|b| b < 0x20) {
            return Err("control character");
        }
        let (key, value) = line.split_once('=').ok_or("field without a value")?;
        let capital = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
        if !key.starts_with(|c: char| c.is_ascii_uppercase()) || !key.bytes().all(capital) {
            return Err("field name");
        }
        // After a space the game takes a name before `=` or `:` as a field of its own, and a
        // separator right after the space can stop its search. The names it looks for start
        // with a letter, so a time's `05:03` is not one of them.
        for word in value.split(' ').skip(1) {
            if let Some(at) = word.find(['=', ':']) {
                if at == 0 || word.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return Err("field inside a value");
                }
            }
        }
        if fields.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)) {
            return Err("field named twice");
        }
        fields.push((key, value));
    }
    Ok(fields)
}

/// Digits only: no sign, space or other base the game's number reading might take otherwise.
fn number(text: &str) -> Option<u32> {
    let digits = !text.is_empty() && text.len() <= 5 && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_message;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn session<'a>(change: Option<(&'a str, &'a str)>) -> Vec<u8> {
        // What the lobby sends (`ses_pairs_for` in ssx3-decomp-server).
        let mut fields = vec![
            ("NAME", "s1"),
            ("SELF", "first"),
            ("HOST", "first"),
            ("OPPO", "second"),
            ("P1", "2"),
            ("P2", "0"),
            ("P3", "0"),
            ("P4", "0"),
            ("AUTH", "1"),
            ("ADDR", "127.0.0.1"),
            ("FROM", "127.0.0.1"),
            ("SEED", "12345"),
            ("WHEN", "2026.12.16 05:03:18"),
            ("RLYPORT", "3958"),
            ("RLYROLE", "0"),
            ("RLYTOK", TOKEN),
        ];
        if let Some((key, value)) = change {
            fields.retain(|(k, _)| *k != key);
            fields.push((key, value));
        }
        wire_message(*b"+ses", &fields)
    }

    fn with_body(body: &[u8]) -> Vec<u8> {
        let mut m = session(None);
        m.truncate(MESSAGE_HEADER);
        m.extend_from_slice(body);
        let len = m.len() as u32;
        m[8..12].copy_from_slice(&len.to_be_bytes());
        m
    }

    #[test]
    fn a_session_the_game_can_start_a_race_from_gives_its_route() {
        let s = Session::parse(&session(None)).unwrap();
        assert_eq!(s.route, Route::new(3958, b'0', TOKEN.to_string()));
        // An empty or absent course leaves the game its own (a challenge's).
        assert!(Session::parse(&session(Some(("P1", "")))).is_ok());
        assert!(Session::parse(&session(Some(("P1", "16")))).is_ok());
        let route = format!("RLYPORT=3958\nRLYROLE=0\nRLYTOK={TOKEN}\n\0");
        assert!(Session::parse(&with_body(route.as_bytes())).is_ok());
    }

    #[test]
    fn a_setup_the_game_could_not_index_is_refused() {
        for (key, value, why) in [
            ("P1", "17", "course"),
            ("P1", "-1", "course"),
            ("P1", "+2", "course"),
            ("P1", " 2", "course"),
            ("P2", "4", "kind"),
            ("P2", "x", "kind"),
            ("RLYTOK", "short", "no relay route"),
            (
                "RLYTOK",
                "0123456789ABCDEF0123456789ABCDEF",
                "no relay route",
            ),
            ("RLYPORT", "0", "no relay route"),
            ("RLYPORT", "65536", "no relay route"),
            ("RLYROLE", "2", "no relay route"),
        ] {
            assert_eq!(
                Session::parse(&session(Some((key, value)))).map(|_| ()),
                Err(why),
                "{key}={value}"
            );
        }
    }

    #[test]
    fn a_session_the_game_might_read_otherwise_is_refused() {
        let route = format!("RLYPORT=3958\nRLYROLE=0\nRLYTOK={TOKEN}\n");
        for (body, why) in [
            // Named twice, or in another case: which one the game takes is its own business.
            (format!("P1=2\n{route}P1=3\n\0"), "field named twice"),
            (format!("P1=2\n{route}p1=3\n\0"), "field name"),
            // The game also reads `name:value`, and starts a field after any control character.
            (format!("P1:3\n{route}\0"), "field without a value"),
            (format!("NAME=x\tP1=3\n{route}\0"), "control character"),
            (format!("P-1=3\n{route}\0"), "field name"),
            (format!("1P=3\n{route}\0"), "field name"),
            // A name in lower or mixed case is the same field to the game.
            (format!("p1=99\n{route}\0"), "field name"),
            (
                format!("P1=2\nRlyPort=3958\nRLYROLE=0\nRLYTOK={TOKEN}\n\0"),
                "field name",
            ),
            (format!("P1=2\n{route}p2=9\n\0"), "field name"),
            // A field inside a value: the game finds it first.
            (
                format!("NAME=x P1=99\nP1=2\n{route}\0"),
                "field inside a value",
            ),
            (format!("NAME=x p1:99\n{route}\0"), "field inside a value"),
            (
                format!("NAME=x 05:03 P1=99\nP1=2\n{route}\0"),
                "field inside a value",
            ),
            // A separator after a space with nothing after it: the game stops looking.
            (format!("NAME=x =\nP1=2\n{route}\0"), "field inside a value"),
            // Text past a NUL: the game never sees it.
            (format!("P1=2\n\0{route}\0"), "control character"),
        ] {
            assert_eq!(
                Session::parse(&with_body(body.as_bytes())).map(|_| ()),
                Err(why),
                "{body:?}"
            );
        }
        assert_eq!(
            Session::parse(&with_body(b"P1=\xff\n\0")).map(|_| ()),
            Err("not text")
        );
        assert_eq!(Session::parse(b"+ses").map(|_| ()), Err("short"));
    }

    /// `TagFieldFind` (`crates/ssx3-game/src/game/dirtysock/tags.rs`): the value of the field
    /// `name` as the game finds it, or `None`. Its fold table is ASCII case.
    fn game_find<'a>(text: &'a [u8], name: &str) -> Option<&'a [u8]> {
        let text = &text[..text.iter().position(|&b| b == 0).unwrap_or(text.len())];
        let name = name.as_bytes();
        for at in (0..text.len()).filter(|&i| matches!(text[i], b'=' | b':')) {
            let next = text.get(at + 1).copied().unwrap_or(0);
            if next < 0x20 && at > 0 && text[at - 1] < 0x21 {
                return None;
            }
            let Some(start) = at.checked_sub(name.len()) else {
                continue;
            };
            let named = text[start..at].eq_ignore_ascii_case(name);
            if named && (start == 0 || text[start - 1] < 0x21) {
                let from = at + 1 + (next == b' ') as usize;
                let to = (from..text.len())
                    .find(|&i| text[i] < 0x20)
                    .unwrap_or(text.len());
                return Some(&text[from..to]);
            }
        }
        None
    }

    #[test]
    fn the_game_finds_every_field_where_this_reads_it() {
        let route = format!("RLYPORT=3958\nRLYROLE=0\nRLYTOK={TOKEN}\n");
        // What the lobby sends, an empty course and none: the game reads the same.
        for body in [
            format!("NAME=s1\nWHEN=2026.12.16 05:03:18\nP1=2\nP2=0\n{route}\0"),
            format!("NAME=a b\nP1=\nP2=0\n{route}\0"),
            format!("{route}\0"),
            String::from_utf8(session(None)[MESSAGE_HEADER..].to_vec()).unwrap(),
        ] {
            let text = body.as_bytes();
            let message = with_body(text);
            let fields = fields(&message).unwrap();
            for key in [
                "NAME", "SELF", "HOST", "OPPO", "P1", "P2", "P3", "P4", "AUTH", "ADDR", "FROM",
                "SEED", "WHEN", "RLYPORT", "RLYROLE", "RLYTOK",
            ] {
                let mine = fields
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.as_bytes());
                assert_eq!(game_find(text, key), mine, "{key} in {body:?}");
            }
        }
        // What is refused above, the game would read otherwise.
        let route = route.as_bytes();
        let other = |body: &[u8], key, theirs: Option<&[u8]>| {
            let text = [body, route, b"\0"].concat();
            assert_eq!(game_find(&text, key), theirs, "{body:?}");
            assert!(Session::parse(&with_body(&text)).is_err(), "{body:?}");
        };
        other(b"p1=99\n", "P1", Some(b"99"));
        other(b"NAME=x P1=99\nP1=2\n", "P1", Some(b"99"));
        other(b"NAME=x p1:99\n", "P1", Some(b"99"));
        other(b"NAME=x =\nP1=2\n", "P1", None);
        other(b"NAME=x 05:03 P1=99\nP1=2\n", "P1", Some(b"99"));
        other(b"P1=2\np1=3\n", "P1", Some(b"2"));
    }
}

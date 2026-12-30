// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The newer ways a web page travels: HTTP/2 in frames, TLS that says what it wants to talk, and
//! QUIC, which HTTP/3 uses instead of TCP. Read as far as it is not encrypted, and no further.

/// Every HTTP/2 connection starts with this, so that an old server notices.
const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// What a layer says: the title of the packet, one line, and the fields.
#[derive(Debug, PartialEq, Eq)]
pub struct Says {
    pub title: String,
    pub summary: String,
    pub fields: Vec<(&'static str, String)>,
}

/// The value at the start in big endian, and what follows it.
fn number(b: &[u8], bytes: usize) -> Option<(usize, &[u8])> {
    let (n, rest) = b.split_at_checked(bytes)?;
    Some((n.iter().fold(0, |sum, b| sum << 8 | usize::from(*b)), rest))
}

/// Frames of HTTP/2, if that is what these bytes are.
pub fn http2(data: &[u8]) -> Option<Says> {
    let starts = data.strip_prefix(PREFACE);
    let mut left = starts.unwrap_or(data);
    let mut fields = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let mut title = None;
    if starts.is_some() {
        fields.push(("Starts with", "PRI * HTTP/2.0, which an older server refuses".to_string()));
    }
    while !left.is_empty() {
        let (length, rest) = number(left, 3)?;
        let ([kind, flags], rest) = rest.split_first_chunk()?;
        let (stream, rest) = number(rest, 4)?;
        let stream = stream & 0x7fff_ffff;
        let name = match (kind, stream, length) {
            (0, 1.., _) => "DATA",
            (1, 1.., _) => "HEADERS",
            (2, 1.., 5) => "PRIORITY",
            (3, 1.., 4) => "RST_STREAM",
            (4, 0, n) if n % 6 == 0 => "SETTINGS",
            (6, 0, 8) => "PING",
            (7, 0, 8..) => "GOAWAY",
            (8, _, 4) => "WINDOW_UPDATE",
            (9, 1.., _) => "CONTINUATION",
            _ => return None,
        };
        // The end may be cut off.
        let body = &rest[..length.min(rest.len())];
        left = &rest[body.len()..];
        names.push(name);
        let on = if stream == 0 { "the connection".into() } else { format!("stream {stream}") };
        let ends = if *kind < 2 && flags & 1 != 0 { ", the last on it" } else { "" };
        let ack = if matches!(kind, 4 | 6) && flags & 1 != 0 { ", understood" } else { "" };
        fields.push(("Frame", format!("{name} on {on}, {length} bytes{ends}{ack}")));
        if *kind == 1 {
            let said = headers(body, *flags);
            if let Some(said) = said {
                title = Some(format!("HTTP/2 {said}"));
                fields.push(("Says", said));
            }
            fields.push(("Headers", "compressed, so not to be read like those of HTTP/1.1".into()));
        } else if *kind == 0 && !body.is_empty() && body.iter().all(|b| !b.is_ascii_control() || *b == b'\n')
        {
            fields.push(("Body", String::from_utf8_lossy(body).trim_end().to_string()));
        }
    }
    let title = title.or_else(|| Some(format!("HTTP/2 {}", names.first()?)))?;
    Some(Says { title, summary: names.join(", "), fields })
}

/// A number of HPACK, whose first byte has room for only some of it (RFC 7541, 5.1).
fn packed(b: &[u8], bits: u32) -> Option<(usize, &[u8])> {
    let (first, mut rest) = b.split_first()?;
    let most = (1usize << bits) - 1;
    let mut n = usize::from(*first) & most;
    if n < most {
        return Some((n, rest));
    }
    for shift in (0..28).step_by(7) {
        let (next, more) = rest.split_first()?;
        rest = more;
        n += usize::from(next & 0x7f) << shift;
        if next & 0x80 == 0 {
            return Some((n, rest));
        }
    }
    None
}

/// The request or the status, as far as they are in the table everyone knows. Other values are
/// compressed letter by letter.
fn headers(b: &[u8], flags: u8) -> Option<String> {
    let mut left = b;
    if flags & 8 != 0 {
        left = left.get(1..)?;
    }
    if flags & 0x20 != 0 {
        left = left.get(5..)?;
    }
    let (mut method, mut path, mut status) = (None, None, None);
    while let Some(first) = left.first() {
        let (index, rest) = match first {
            0x80.. => packed(left, 7)?,
            0x40.. => packed(left, 6)?,
            0x20.. => packed(left, 5)?,
            _ => packed(left, 4)?,
        };
        left = rest;
        if *first >= 0x80 {
            match index {
                2 => method = Some("GET"),
                3 => method = Some("POST"),
                4 => path = Some("/"),
                5 => path = Some("/index.html"),
                8..=14 => status = [200, 204, 206, 304, 400, 404, 500].get(index - 8),
                _ => {}
            }
        } else if !(0x20..0x40).contains(first) {
            for _ in 0..if index == 0 { 2 } else { 1 } {
                let Some((length, rest)) = packed(left, 7) else { return said(method, path, status) };
                left = rest.get(length..).unwrap_or_default();
            }
        }
    }
    said(method, path, status)
}

fn said(method: Option<&str>, path: Option<&str>, status: Option<&u16>) -> Option<String> {
    match (method, status) {
        (Some(m), _) => Some([m, path.unwrap_or_default()].join(" ").trim_end().to_string()),
        (None, Some(200)) => Some("200 OK".into()),
        (None, Some(s)) => Some(s.to_string()),
        (None, None) => None,
    }
}

/// A record of TLS. Its first one, the hello, is not encrypted yet.
pub fn tls(data: &[u8]) -> Option<Says> {
    let [kind @ 20..=23, 3, ..] = data else { return None };
    let hello = (*kind == 22).then(|| data.get(5)).flatten();
    let what = match (kind, hello) {
        (22, Some(1)) => "client hello",
        (22, Some(2)) => "server hello",
        (22, _) => "handshake",
        (20, _) => "keys agreed",
        (21, _) => "alert",
        _ => "encrypted data",
    };
    let mut fields = vec![("Says", what.to_string())];
    let mut summary = what.to_string();
    if hello == Some(&1)
        && let Some((name, speaks)) = client_hello(&data[5..])
    {
        fields.extend(name.map(|n| ("For the server", n)));
        if !speaks.is_empty() {
            summary += &format!(", wants to speak {}", speaks.join(" or "));
            fields.push(("Wants to speak", speaks.join(", ")));
        }
    }
    if *kind == 23 {
        fields.push(("Inside", "only the two ends can read it, so there is no layer 7 here".into()));
    }
    Some(Says { title: format!("TLS {what}"), summary, fields })
}

/// The name of the server, and the protocols offered. The end may be cut off.
fn client_hello(b: &[u8]) -> Option<(Option<String>, Vec<String>)> {
    // Type, length, version and random number.
    let mut left = b.get(4 + 2 + 32..)?;
    for size in [1, 2, 1] {
        let (length, rest) = number(left, size)?;
        left = rest.get(length..)?;
    }
    left = left.get(2..)?;
    let (mut name, mut speaks) = (None, Vec::new());
    while let Some((kind, rest)) = number(left, 2) {
        let Some((length, rest)) = number(rest, 2) else { break };
        let Some(body) = rest.get(..length) else { break };
        left = &rest[length..];
        match kind {
            0 => name = body.get(5..).map(|n| String::from_utf8_lossy(n).into_owned()),
            16 => {
                let mut list = body.get(2..)?;
                while let Some((length, rest)) = number(list, 1) {
                    speaks.push(String::from_utf8_lossy(rest.get(..length)?).into_owned());
                    list = &rest[length..];
                }
            }
            _ => {}
        }
    }
    Some((name, speaks))
}

/// A number of QUIC, which says itself how long it is (RFC 9000, 16).
fn variable(b: &[u8]) -> Option<(usize, &[u8])> {
    let bytes = 1usize << (b.first()? >> 6);
    let (n, rest) = number(b, bytes)?;
    Some((n & ((1usize << (bytes * 8 - 2)) - 1), rest))
}

/// What is in a datagram of QUIC version 1. One can hold several packets.
pub fn quic(data: &[u8]) -> Option<Says> {
    let mut left = data;
    let mut names: Vec<&str> = Vec::new();
    let mut fields = Vec::new();
    while let Some(first) = left.first() {
        if first & 0x40 == 0 {
            break;
        }
        if first & 0x80 == 0 {
            names.push("data");
            break;
        }
        let Some((1, rest)) = number(&left[1..], 4) else { break };
        let kind = first >> 4 & 3;
        names.push(["Initial", "early data", "Handshake", "Retry"][usize::from(kind)]);
        let mut rest = rest;
        for name in ["To connection", "From connection"] {
            let (length, more) = number(rest, 1)?;
            let id = more.get(..length)?;
            rest = &more[length..];
            if names.len() == 1 && length > 0 {
                fields.push((name, id.iter().map(|b| format!("{b:02x}")).collect::<String>()));
            }
        }
        if kind == 3 {
            break;
        }
        if kind == 0 {
            let (token, more) = variable(rest)?;
            rest = more.get(token..)?;
        }
        let (length, rest) = variable(rest)?;
        left = rest.get(length..).unwrap_or_default();
    }
    let first = *names.first()?;
    let means = match first {
        "Initial" => "greets, and brings the TLS hello along",
        "Handshake" => "agrees on keys",
        "Retry" => "asks to show that the address is real",
        _ => "carries data, in order and acknowledged like TCP's",
    };
    names.dedup();
    let names = names.join(" + ");
    fields.insert(0, ("Says", format!("{names} ({means})")));
    Some(Says { title: format!("QUIC {names}"), summary: format!("{names}: {means}"), fields })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    fn field<'a>(says: &'a Says, name: &str) -> Vec<&'a str> {
        says.fields.iter().filter(|(n, _)| *n == name).map(|(_, v)| v.as_str()).collect()
    }

    // Recorded between curl and Caddy.
    const ASKS: &str = "505249202a20485454502f322e300d0a0d0a534d0d0a0d0a0000120400000000000003000000640004000100000002000000000000040800000000003e7f000100001701050000000182864103737276847a8825b650c3cb85a5c353032a2f2a";
    const ANSWERS: &str = "000037010400000001885f92497ca58ae819aafb50938ec415305a99567b7684bc3924f55c0236356196e4593e94640a5f29141004e28166e32d5c65c53168df";
    const PAGE: &str = "00004100010000000154686973206973207372762e20596f7520617265203132372e302e302e312c20616e642061736b656420666f72207372762f2077697468207b70726f746f7d2e0a";
    const HELLO: &str = "160301060d0100060903034a67fe241bdaaf39960e3c306b8c74354be0de974933930989a06f0e6bb55dca207086e67e3c683ca87d973c5a6b5d22924043b3ef609174f88ead641e6ef19f14003c130213031301c02cc030009fcca9cca8ccaac02bc02f009ec024c028006bc023c0270067c00ac0140039c009c0130033009d009c003d003c0035002f01000584ff01000100000000080006000003737276000b000403000102000a0012001011ec001d0017001e0018001901000101001000050003026832001600000017000000310000000d0036003409050906090404030503060308070808081a081b081c0809080a080b08040805080604010501060103030301";
    const INITIAL: &str = "c10000000108946e512e36bcccca0000449ebb5ad8d8227c88bd9aebba023bf48db039440dc648f8";
    const TWO: &str = "c200000001000408bcc3a1004017acd7978e823b8c0b816a2ebc138ba699378366d5a48d28ef00000001000408bcc3a1404548825a17255cd19df1f88d379a9ffe9f2ae6b9b214e2343c95a5690817150072464afb463adac249acd91419cbc602b9a9095be15f46bc5a4f9132b35f212e0f71a9e803f04d9311610d95e6e69edc1973214a5aed5f1f456aedeecc2ad21e4ed08313ac2412b53f8100d1dbdf45b278";

    #[test]
    fn http2_is_read_frame_by_frame() {
        let asks = http2(&hex(ASKS)).unwrap();
        assert_eq!(asks.title, "HTTP/2 GET /");
        assert_eq!(asks.summary, "SETTINGS, WINDOW_UPDATE, HEADERS");
        assert!(field(&asks, "Frame")[2].starts_with("HEADERS on stream 1"), "{asks:?}");
        assert_eq!(http2(&hex(ANSWERS)).unwrap().title, "HTTP/2 200 OK");
        let page = http2(&hex(PAGE)).unwrap();
        assert_eq!(page.title, "HTTP/2 DATA");
        assert!(field(&page, "Body")[0].starts_with("This is srv."), "{page:?}");
    }

    #[test]
    fn other_bytes_are_not_taken_for_http2() {
        for other in [&b"GET / HTTP/1.1\r\n\r\n"[..], b"\x01\x02", b"", b"hello, this is a longer text"] {
            assert_eq!(http2(other), None);
        }
    }

    #[test]
    fn bytes_cut_off_anywhere_do_no_harm() {
        for all in [ASKS, ANSWERS, PAGE, HELLO, INITIAL, TWO].map(hex) {
            for end in 0..all.len() {
                let _ = (http2(&all[..end]), tls(&all[..end]), quic(&all[..end]));
            }
        }
    }

    #[test]
    fn a_tls_hello_says_what_it_wants_to_speak() {
        let hello = tls(&hex(HELLO)).unwrap();
        assert_eq!(hello.summary, "client hello, wants to speak h2");
        assert_eq!(field(&hello, "For the server"), ["srv"]);
        assert_eq!(tls(&[23, 3, 3, 0, 1, 7]).unwrap().title, "TLS encrypted data");
        assert_eq!(tls(b"GET"), None);
    }

    #[test]
    fn a_datagram_can_hold_two_quic_packets() {
        let first = quic(&hex(INITIAL)).unwrap();
        assert_eq!(first.title, "QUIC Initial");
        assert_eq!(field(&first, "To connection").len(), 1);
        assert!(quic(&hex(TWO)).unwrap().title.starts_with("QUIC Initial + "), "{:?}", quic(&hex(TWO)));
        assert_eq!(quic(&[0x59, 1, 2, 3]).unwrap().title, "QUIC data");
        assert_eq!(quic(&[0x01, 1, 2, 3]), None);
    }
}

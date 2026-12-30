// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Packets that belong together: who talked to whom, over what, and what it took. This is where
//! the versions of HTTP differ, and one packet alone does not show it.

use serde::Serialize;

use crate::journey::Journey;
use crate::packet::Packet;

/// Everything between two ports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Connection {
    /// Its first packet, as a number in the list it was made from.
    pub first: usize,
    pub client: String,
    pub server: String,
    /// The protocols it is made of, the highest first.
    pub over: Vec<String>,
    /// How often one side has to wait for the other before the client can ask for anything.
    pub round_trips: usize,
    pub packets: usize,
    pub bytes: usize,
    /// From the first packet to the last one setting out, in microseconds.
    pub lasted: u64,
}

impl Connection {
    /// `HTTP/2 · TLS · TCP`
    pub fn title(&self) -> String {
        self.over.join(" · ")
    }

    pub fn summary(&self) -> String {
        let trips = match self.round_trips {
            1 => "1 round trip".to_string(),
            n => format!("{n} round trips"),
        };
        format!(
            "{} → {}: {trips} before it can ask, {} packets, {} bytes, {:.1} ms",
            self.client,
            self.server,
            self.packets,
            self.bytes,
            self.lasted as f64 / 1000.0
        )
    }
}

fn value<'a>(packet: &'a Packet, protocol: &str, name: &str) -> Option<&'a str> {
    let layer = packet.layers.iter().find(|l| l.protocol == protocol)?;
    layer.fields.iter().find(|f| f.name == name).map(|f| f.value.as_str())
}

/// The two ends of a packet, address and port, in an order that is the same for the answer.
fn ends(packet: &Packet) -> Option<(&'static str, [(String, String); 2])> {
    let ip = packet.layers.iter().find(|l| matches!(l.protocol.as_str(), "IPv4" | "IPv6"))?;
    let on = ["TCP", "UDP"].into_iter().find(|p| packet.layers.iter().any(|l| l.protocol == *p))?;
    let end =
        |address, port| Some((value(packet, &ip.protocol, address)?.into(), value(packet, on, port)?.into()));
    let mut ends = [end("From", "From port")?, end("To", "To port")?];
    ends.sort();
    Some((on, ends))
}

/// The connections in the order they began.
pub fn connections<'a>(journeys: impl IntoIterator<Item = (usize, &'a Journey)>) -> Vec<Connection> {
    let mut groups: Vec<(_, Vec<(usize, &Journey)>)> = Vec::new();
    for (n, j) in journeys {
        let Some(key) = ends(&j.hops[0].packet) else { continue };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, all)) => all.push((n, j)),
            None => groups.push((key, vec![(n, j)])),
        }
    }
    groups.into_iter().map(|((on, _), all)| connection(on, &all)).collect()
}

fn connection(on: &str, all: &[(usize, &Journey)]) -> Connection {
    let (first, opens) = all[0];
    let packets = || all.iter().map(|(_, j)| &j.hops[0].packet);
    let has = |protocol: &str| packets().any(|p| p.layers.iter().any(|l| l.protocol == protocol));
    let says = |protocol: &str, what: &str| {
        packets().filter_map(|p| value(p, protocol, "Says")).any(|v| v.starts_with(what))
    };
    let wants = packets().find_map(|p| value(p, "TLS", "Wants to speak"));
    let named = |alpn: &str| match alpn {
        "h2" => "HTTP/2".to_string(),
        "http/1.1" => "HTTP/1.1".to_string(),
        other => other.to_string(),
    };
    let top = match wants {
        Some(w) => Some(w.split(", ").map(named).collect::<Vec<_>>().join(" or ")),
        None if has("HTTP/2") => Some("HTTP/2".into()),
        None if has("HTTP") => Some("HTTP/1.1".into()),
        // Encrypted from the first packet on. It is what this port is for.
        None if has("QUIC") => Some("HTTP/3".into()),
        None if has("DNS") => Some("DNS".into()),
        None => None,
    };
    let below = ["TLS", "QUIC"].into_iter().filter(|p| has(p)).chain([on]).map(String::from);
    let trips = [
        packets().any(|p| value(p, "TCP", "Flags").is_some_and(|f| f.starts_with("SYN"))),
        says("TLS", "client hello"),
        says("QUIC", "Initial"),
        says("QUIC", "Retry"),
    ];
    let name = |stop: Option<&String>| stop.map_or("outside", |n| n).to_string();
    // It was not for those that a switch sent it to in vain.
    let got = opens.hops.iter().rev().find_map(|h| h.to.last());
    Connection {
        first,
        client: name(opens.hops[0].from.as_ref()),
        server: name(got),
        over: top.into_iter().chain(below).collect(),
        round_trips: trips.into_iter().filter(|t| *t).count(),
        packets: all.len(),
        bytes: all.iter().map(|(_, j)| j.hops[0].length).sum(),
        lasted: all.iter().map(|(_, j)| j.hops[0].at).max().unwrap_or(0) - opens.hops[0].at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Traffic, journey::Frame};

    const PC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const SRV: [u8; 6] = [2, 0, 0, 0, 0, 2];

    /// A packet between port 5000 of pc and a port of srv. `flags` are those of TCP, none is UDP.
    fn packet(at: u64, asks: bool, port: u16, flags: Option<u8>, data: &[u8]) -> Frame {
        let (from, to) = if asks { ((PC, 1, 5000), (SRV, 2, port)) } else { ((SRV, 2, port), (PC, 1, 5000)) };
        let ports = [from.2.to_be_bytes(), to.2.to_be_bytes()].concat();
        let (kind, head) = match flags {
            Some(f) => (6, [&ports[..], &[0; 8], &[0x50, f, 0, 9, 0, 0, 0, 0]].concat()),
            None => (17, [&ports[..], &(data.len() as u16 + 8).to_be_bytes(), &[0, 0]].concat()),
        };
        let length = (20 + head.len() + data.len()) as u16;
        let ip = [&[0x45, 0][..], &length.to_be_bytes(), &[0, at as u8, 0, 0, 64, kind, 0, 0]].concat();
        let ip = [&ip[..], &[10, 0, 0, from.1, 10, 0, 0, to.1]].concat();
        let bytes = [&to.0[..], &from.0, &[8, 0], &ip, &head, data].concat();
        let node = if asks { "pc" } else { "srv" };
        Frame {
            node: node.into(),
            link: "a".into(),
            mac: from.0,
            sent: None,
            switch: false,
            at,
            length: bytes.len(),
            bytes,
        }
    }

    fn found(frames: Vec<Frame>) -> Vec<Connection> {
        let mut traffic = Traffic::default();
        for f in frames {
            // It arrives, too.
            let (node, mac) = if f.node == "pc" { ("srv", SRV) } else { ("pc", PC) };
            let arrives = Frame { node: node.into(), mac, at: f.at + 1, ..f.clone() };
            assert!(traffic.add(f) && traffic.add(arrives));
        }
        connections(traffic.journeys(|_| false).iter().enumerate())
    }

    #[test]
    fn quic_asks_after_one_round_trip_and_tcp_alone_needs_that_too() {
        let hello = [0xc1, 0, 0, 0, 1, 1, 7, 0, 0, 1, 0];
        let all = found(vec![
            packet(10, true, 80, Some(2), b""),
            packet(20, false, 80, Some(0x12), b""),
            packet(30, true, 443, None, &hello),
            packet(40, true, 80, Some(0x18), b"GET / HTTP/1.1\r\nHost: srv\r\n\r\n"),
            packet(50, false, 443, None, &hello),
            packet(1060, true, 443, None, &[0x41, 1, 2, 3]),
        ]);
        let titles: Vec<_> = all.iter().map(Connection::title).collect();
        assert_eq!(titles, ["HTTP/1.1 · TCP", "HTTP/3 · TLS · QUIC · UDP"]);
        assert_eq!((all[0].packets, all[0].round_trips, all[1].round_trips), (3, 1, 1));
        assert_eq!((all[1].first, all[1].lasted), (2, 1030));
        assert!(all[1].summary().starts_with("pc → srv: 1 round trip before it can ask, 3 packets,"));
    }

    #[test]
    fn a_ping_is_no_connection() {
        let mut ping = packet(1, true, 80, None, b"");
        ping.bytes[23] = 1;
        assert!(found(vec![ping]).is_empty());
    }
}

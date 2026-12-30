// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the bytes on a cable say, layer by layer.
//!
//! Only what these labs carry is read: enough to see how the layers wrap each other, not a
//! replacement for Wireshark. What is not known is named by its number, never guessed.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde::Serialize;

use crate::topology::Family;
use crate::{control, web};

/// The seven layers, from the bottom: name, and what each is for.
pub const OSI: [(&str, &str); 7] = [
    ("Physical", "Bits on a cable"),
    ("Data link", "From one device to the next one on the same link"),
    ("Network", "From network to network, all the way"),
    ("Transport", "Between two programs: which one, in what order, and nothing lost"),
    ("Session", "Who is talking to whom for how long"),
    ("Presentation", "How data is written: encoding, encryption"),
    ("Application", "What the programs say to each other"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Field {
    pub name: &'static str,
    pub value: String,
    /// What it was on the cable before, where the node in between changed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Layer {
    /// 1 to 7, an index into [`OSI`] that starts at one.
    pub osi: u8,
    pub protocol: String,
    /// One line that says what matters.
    pub summary: String,
    pub fields: Vec<Field>,
    /// The node in between put it on: a VLAN tag.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Packet {
    /// From the bottom, as they are on the cable.
    pub layers: Vec<Layer>,
    /// The packet in a few words, such as `TCP SYN`.
    pub title: String,
    pub family: Option<Family>,
    /// Nobody asked for it: routers greeting each other, and IPv6 looking after itself.
    pub housekeeping: bool,
    /// Equal for the same packet on every cable, whatever routers and NAT change on the way.
    #[serde(skip)]
    pub identity: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn v4_at(b: &[u8], at: usize) -> Option<Ipv4Addr> {
    Some(Ipv4Addr::from(u32_at(b, at)?))
}

fn v6_at(b: &[u8], at: usize) -> Option<Ipv6Addr> {
    Some(Ipv6Addr::from(<[u8; 16]>::try_from(b.get(at..at + 16)?).ok()?))
}

fn mac_at(b: &[u8], at: usize) -> Option<String> {
    Some(b.get(at..at + 6)?.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
}

/// What a frame carries. Below 0x0600 the number is a length, and the frame an older kind.
fn ether_type(number: u16) -> String {
    match number {
        ..0x0600 => "802.2".into(),
        0x0800 => "IPv4".into(),
        0x0806 => "ARP".into(),
        0x8100 => "802.1Q, a VLAN tag".into(),
        0x86dd => "IPv6".into(),
        0x88cc => "LLDP".into(),
        k => format!("type {k:#06x}"),
    }
}

fn protocol(number: u8) -> String {
    match number {
        0 => "Options".into(),
        1 => "ICMP".into(),
        2 => "IGMP".into(),
        6 => "TCP".into(),
        17 => "UDP".into(),
        58 => "ICMPv6".into(),
        47 => "GRE".into(),
        88 => "EIGRP".into(),
        89 => "OSPF".into(),
        112 => "VRRP".into(),
        n => format!("protocol {n}"),
    }
}

impl Packet {
    /// Reads an Ethernet frame, which may be cut off at the end.
    pub fn read(frame: &[u8]) -> Packet {
        let mut p = Packet { title: "Ethernet".into(), housekeeping: true, ..Packet::default() };
        // Reading stops at the first thing that is missing, and what was read stays.
        let _ = p.ethernet(frame);
        p
    }

    pub fn layer(&self, osi: u8) -> impl Iterator<Item = &Layer> {
        self.layers.iter().filter(move |l| l.osi == osi)
    }

    fn add(&mut self, osi: u8, protocol: &str, summary: String, fields: Vec<(&'static str, String)>) {
        let fields = fields.into_iter().map(|(name, value)| Field { name, value, was: None }).collect();
        self.layers.push(Layer { osi, protocol: protocol.into(), summary, fields, added: false });
    }

    /// Something a person or a program of theirs set off.
    fn is(&mut self, title: String) {
        self.title = title;
        self.housekeeping = false;
    }

    fn ethernet(&mut self, b: &[u8]) -> Option<()> {
        let (to, from, kind) = (mac_at(b, 0)?, mac_at(b, 6)?, u16_at(b, 12)?);
        let carries = ether_type(kind);
        let everyone = if b[0] & 1 == 0 {
            ""
        } else if b[..6] == [0xff; 6] {
            " (everyone)"
        } else {
            " (a group)"
        };
        let summary = format!("{from} → {to}{everyone}");
        let fields = vec![("From", from), ("To", format!("{to}{everyone}")), ("Carries", carries.clone())];
        self.add(2, "Ethernet", summary, fields);
        self.title = carries;
        let (mut kind, mut rest) = (kind, &b[14..]);
        if kind == 0x8100 {
            let (tag, inside) = (u16_at(rest, 0)?, u16_at(rest, 2)?);
            let (vlan, priority) = (tag & 0x0fff, tag >> 13);
            let carries = ether_type(inside);
            let fields = vec![
                ("VLAN", vlan.to_string()),
                ("Priority", format!("{priority} of 7")),
                ("Carries", carries.clone()),
            ];
            self.add(2, "802.1Q", format!("VLAN {vlan}"), fields);
            self.title = carries;
            (kind, rest) = (inside, &rest[4..]);
        }
        // Each switch writes a greeting of its own, and passes none on.
        if kind < 0x0600 {
            return self.spanning_tree(rest);
        }
        self.identity = rest.to_vec();
        match kind {
            0x0800 => self.ipv4(rest),
            0x0806 => self.arp(rest),
            0x86dd => self.ipv6(rest),
            0x88cc => {
                // Meant for the next device, which passes it on to nobody.
                self.identity.clear();
                self.says(2, "LLDP", control::lldp(rest)?);
                Some(())
            }
            _ => None,
        }
    }

    /// Devices talk to each other, and nobody asked for it.
    fn says(&mut self, osi: u8, protocol: &str, says: web::Says) {
        self.add(osi, protocol, says.summary, says.fields);
        self.is_only(&says.title);
    }

    /// What switches tell each other so that no frame runs in a circle.
    fn spanning_tree(&mut self, b: &[u8]) -> Option<()> {
        if b.get(..3)? != [0x42, 0x42, 3] {
            return None;
        }
        let b = &b[3..];
        self.title = "STP".into();
        if *b.get(3)? == 0x80 {
            let says = "the network has changed";
            self.add(2, "STP", says.into(), vec![("Says", says.into())]);
            self.is_only("STP the network has changed");
            return Some(());
        }
        let switch = |at| Some(format!("{} {}", u16_at(b, at)?, mac_at(b, at + 2)?));
        let (root, cost, sender) = (switch(5)?, u32_at(b, 13)?, switch(17)?);
        let changed = b.get(4)? & 1 != 0;
        let mine = root == sender;
        let summary = match mine {
            true => format!("I am the root: {root}"),
            false => format!("The root is {root}, {cost} away from me"),
        };
        let mut fields = vec![
            ("Root", root.clone()),
            ("Cost to the root", cost.to_string()),
            ("Sender", sender),
            ("Port", (u16_at(b, 25)? & 0x0fff).to_string()),
            ("Forward delay", format!("{} s", b.get(33)?)),
        ];
        if changed {
            fields.push(("Flag", "the network has changed".into()));
        }
        self.add(2, "STP", summary, fields);
        self.is_only(if mine { "STP I am the root" } else { "STP I know the root" });
        Some(())
    }

    /// Something nobody asked for.
    fn is_only(&mut self, title: &str) {
        self.title = title.into();
        self.housekeeping = true;
    }

    fn arp(&mut self, b: &[u8]) -> Option<()> {
        self.family = Some(Family::V4);
        let (asks, asker, answer, wanted) = (u16_at(b, 6)? == 1, v4_at(b, 14)?, mac_at(b, 8)?, v4_at(b, 24)?);
        let title = if asks { format!("ARP who has {wanted}?") } else { format!("ARP {asker} is here") };
        let (summary, fields) = if asks {
            (
                format!("Who has {wanted}? Tell {asker}"),
                vec![
                    ("Asks", "who has this address?".into()),
                    ("Address", wanted.to_string()),
                    ("Asker", asker.to_string()),
                ],
            )
        } else {
            (
                format!("{asker} is at {answer}"),
                vec![
                    ("Answers", "I have this address".into()),
                    ("Address", asker.to_string()),
                    ("Is at", answer),
                ],
            )
        };
        self.add(2, "ARP", summary, fields);
        self.is(title);
        Some(())
    }

    fn ipv4(&mut self, b: &[u8]) -> Option<()> {
        self.family = Some(Family::V4);
        let header = usize::from(b.first()? & 0x0f) * 4;
        let (ttl, carries, from, to) = (*b.get(8)?, *b.get(9)?, v4_at(b, 12)?, v4_at(b, 16)?);
        let length = u16_at(b, 2)?;
        self.add(
            3,
            "IPv4",
            format!("{from} → {to}, TTL {ttl}"),
            vec![
                ("From", from.to_string()),
                ("To", to.to_string()),
                ("TTL", ttl.to_string()),
                ("Carries", protocol(carries)),
                ("Length", format!("{length} bytes")),
                ("Identification", u16_at(b, 4)?.to_string()),
            ],
        );
        let fragment = u16_at(b, 6)? & 0x1fff;
        let rest = b.get(header..)?;
        self.identity = [&b[4..8], &[carries], rest].concat();
        let start = self.identity.len() - rest.len();
        if fragment != 0 {
            self.is("IPv4 fragment".into());
            return Some(());
        }
        // Ethernet pads short frames. The packet knows its own length.
        let length = usize::from(length).saturating_sub(header).min(rest.len());
        self.transport(carries, &rest[..length], start)
    }

    fn ipv6(&mut self, b: &[u8]) -> Option<()> {
        self.family = Some(Family::V6);
        let (limit, from, to) = (*b.get(7)?, v6_at(b, 8)?, v6_at(b, 24)?);
        let (mut carries, mut at) = (*b.get(6)?, 40);
        // Hop-by-hop options, which multicast reports have.
        if carries == 0 {
            carries = *b.get(at)?;
            at += 8 + usize::from(*b.get(at + 1)?) * 8;
        }
        self.add(
            3,
            "IPv6",
            format!("{from} → {to}, hop limit {limit}"),
            vec![
                ("From", from.to_string()),
                ("To", to.to_string()),
                ("Hop limit", limit.to_string()),
                ("Carries", protocol(carries)),
                ("Length", format!("{} bytes after the header", u16_at(b, 4)?)),
                ("Flow label", format!("{:#07x}", u32_at(b, 0)? & 0x000f_ffff)),
            ],
        );
        let rest = b.get(at..)?;
        self.identity = [&b[1..4], &[carries], rest].concat();
        let start = self.identity.len() - rest.len();
        self.transport(carries, rest, start)
    }

    /// `start` is where these bytes are in the identity.
    fn transport(&mut self, carries: u8, b: &[u8], start: usize) -> Option<()> {
        let checksum = match carries {
            1 | 58 => 2,
            6 => 16,
            17 => 6,
            _ => usize::MAX,
        };
        if let Some(sum) = start.checked_add(checksum).and_then(|at| self.identity.get_mut(at..at + 2)) {
            sum.fill(0);
        }
        match carries {
            1 => self.icmp(b, "ICMP"),
            6 => self.tcp(b),
            17 => self.udp(b),
            58 => self.icmp6(b),
            89 => {
                let kind = match b.get(1)? {
                    1 => "hello",
                    2 => "database description",
                    3 => "link state request",
                    4 => "link state update",
                    5 => "link state acknowledgment",
                    _ => "message",
                };
                let version = b[0];
                let router = v4_at(b, 4)?;
                let fields = vec![
                    ("Says", kind.to_string()),
                    ("Version", version.to_string()),
                    ("Router", router.to_string()),
                ];
                self.add(3, "OSPF", format!("{kind}, from router {router}"), fields);
                self.title = format!("OSPF {kind}");
                Some(())
            }
            112 => {
                self.says(3, "VRRP", control::vrrp(b, self.family?)?);
                Some(())
            }
            n => {
                self.title = protocol(n);
                self.housekeeping = n == 2;
                Some(())
            }
        }
    }

    fn icmp(&mut self, b: &[u8], name: &str) -> Option<()> {
        let v6 = name == "ICMPv6";
        let (kind, code) = (*b.first()?, *b.get(1)?);
        let echo = match (v6, kind) {
            (false, 8) | (true, 128) => Some("echo request"),
            (false, 0) | (true, 129) => Some("echo reply"),
            _ => None,
        };
        if let Some(echo) = echo {
            let (id, number) = (u16_at(b, 4)?, u16_at(b, 6)?);
            let fields = vec![
                ("Says", echo.to_string()),
                ("Identifier", id.to_string()),
                ("Number", number.to_string()),
                ("Data", format!("{} bytes", b.len() - 8)),
            ];
            self.add(3, name, format!("{echo}, number {number}"), fields);
            self.is(format!("{name} {echo}"));
            return Some(());
        }
        let trouble = match (v6, kind, code) {
            (false, 11, _) | (true, 3, _) => "time exceeded",
            (false, 3, 0) | (true, 1, 0) => "no route to the network",
            (false, 3, 1) | (true, 1, 3) => "host unreachable",
            (false, 3, 3) | (true, 1, 4) => "port unreachable",
            (false, 3, 4) | (true, 2, _) => "packet too big",
            (false, 3, 9 | 10 | 13) | (true, 1, 1) => "forbidden",
            (false, 5, _) | (true, 137, _) => "redirect",
            (false, 3, _) | (true, 1, _) => "unreachable",
            _ => {
                let kind = format!("type {kind}");
                self.add(3, name, kind.clone(), vec![("Says", kind.clone())]);
                self.title = format!("{name} {kind}");
                return Some(());
            }
        };
        let mut fields = vec![("Says", trouble.to_string())];
        let about = b.get(8..).and_then(|inner| {
            if v6 { v6_at(inner, 24).map(|a| a.to_string()) } else { v4_at(inner, 16).map(|a| a.to_string()) }
        });
        let summary = match about {
            Some(to) if kind != 5 && kind != 137 => {
                fields.push(("About a packet to", to.clone()));
                format!("{trouble}, about a packet to {to}")
            }
            _ => trouble.to_string(),
        };
        self.add(3, name, summary, fields);
        self.is(format!("{name} {trouble}"));
        Some(())
    }

    fn icmp6(&mut self, b: &[u8]) -> Option<()> {
        // An address that asks for itself, to learn whether someone else has it.
        let alone = self.layers.last().is_some_and(|l| l.fields[0].value == "::");
        // The option with a MAC address follows the target.
        let mac = || (*b.get(25)? == 1).then(|| mac_at(b, 26)).flatten();
        match *b.first()? {
            135 => {
                let target = v6_at(b, 8)?;
                let mut fields =
                    vec![("Asks", "who has this address?".to_string()), ("Address", target.to_string())];
                fields.extend(mac().map(|m| ("Asker is at", m)));
                self.add(3, "ICMPv6", format!("Who has {target}?"), fields);
                self.is(format!("ICMPv6 who has {target}?"));
                self.housekeeping = alone;
                Some(())
            }
            136 => {
                let target = v6_at(b, 8)?;
                let at = mac();
                let summary = match &at {
                    Some(mac) => format!("{target} is at {mac}"),
                    None => format!("{target} is here"),
                };
                let mut fields =
                    vec![("Answers", "I have this address".to_string()), ("Address", target.to_string())];
                fields.extend(at.map(|m| ("Is at", m)));
                self.add(3, "ICMPv6", summary, fields);
                self.is(format!("ICMPv6 {target} is here"));
                Some(())
            }
            134 if let Some(says) = control::router_advertisement(b) => {
                self.says(3, "ICMPv6", says);
                Some(())
            }
            kind @ (130..=134 | 143) => {
                let what = match kind {
                    133 => "is a router here?",
                    134 => "I am a router",
                    _ => "multicast groups",
                };
                self.add(3, "ICMPv6", what.into(), vec![("Says", what.into())]);
                self.title = format!("ICMPv6 {what}");
                Some(())
            }
            _ => self.icmp(b, "ICMPv6"),
        }
    }

    fn tcp(&mut self, b: &[u8]) -> Option<()> {
        let (from, to) = (u16_at(b, 0)?, u16_at(b, 2)?);
        let (sequence, acknowledges) = (u32_at(b, 4)?, u32_at(b, 8)?);
        let (header, bits) = (usize::from(*b.get(12)? >> 4) * 4, *b.get(13)?);
        let flags: Vec<&str> = [(2, "SYN"), (1, "FIN"), (4, "RST"), (8, "PSH"), (16, "ACK")]
            .into_iter()
            .filter(|(bit, _)| bits & bit != 0)
            .map(|(_, name)| name)
            .collect();
        let data = b.get(header..).unwrap_or_default();
        let means = match () {
            _ if bits & 4 != 0 => "refuses or breaks off",
            _ if bits & 2 != 0 && bits & 16 != 0 => "agrees to a connection",
            _ if bits & 2 != 0 => "asks for a connection",
            _ if bits & 1 != 0 => "has nothing more to say",
            _ if !data.is_empty() => "carries data",
            _ => "got everything so far",
        };
        let flags = flags.join(" ");
        let mut fields = vec![
            ("From port", from.to_string()),
            ("To port", to.to_string()),
            ("Flags", format!("{flags} ({means})")),
            ("Sequence", sequence.to_string()),
        ];
        if bits & 16 != 0 {
            fields.push(("Acknowledges", acknowledges.to_string()));
        }
        fields.push(("Window", u16_at(b, 14)?.to_string()));
        self.add(4, "TCP", format!("port {from} → {to}, {flags}: {means}"), fields);
        self.is(format!("TCP {flags}"));
        self.application(from, to, data)
    }

    fn udp(&mut self, b: &[u8]) -> Option<()> {
        let (from, to, length) = (u16_at(b, 0)?, u16_at(b, 2)?, u16_at(b, 4)?);
        let fields = vec![
            ("From port", from.to_string()),
            ("To port", to.to_string()),
            ("Length", format!("{length} bytes")),
        ];
        self.add(4, "UDP", format!("port {from} → {to}"), fields);
        self.is(format!("UDP to port {to}"));
        self.application(from, to, b.get(8..).unwrap_or_default())
    }

    fn application(&mut self, from: u16, to: u16, data: &[u8]) -> Option<()> {
        let udp = self.layers.last()?.protocol == "UDP";
        if data.is_empty() {
            return None;
        }
        if udp && (from == 53 || to == 53) {
            return self.dns(data);
        }
        let is = |ports: [u16; 2]| udp && ports.contains(&from) && ports.contains(&to);
        let asks = if is([67, 68]) {
            control::dhcp(data).map(|s| ("DHCP", s))
        } else if is([546, 547]) {
            control::dhcp6(data).map(|s| ("DHCPv6", s))
        } else {
            None
        };
        if let Some((name, says)) = asks {
            self.add(7, name, says.summary, says.fields);
            self.is(says.title);
            return Some(());
        }
        if (is([520, 520]) || is([521, 521]))
            && let Some(says) = control::rip(data, self.family?)
        {
            self.says(7, if from == 520 { "RIP" } else { "RIPng" }, says);
            return Some(());
        }
        if !udp && let Some(says) = web::tls(data) {
            self.add(6, "TLS", says.summary, says.fields);
            self.is(says.title);
            return Some(());
        }
        if !udp && let Some(says) = web::http2(data) {
            self.add(7, "HTTP/2", says.summary, says.fields);
            self.is(says.title);
            return Some(());
        }
        if udp
            && (from == 443 || to == 443)
            && let Some(says) = web::quic(data)
        {
            self.add(4, "QUIC", says.summary, says.fields);
            let inside = "inside QUIC, which does not work without it";
            let hidden = "only the two ends can read it, so there is no layer 7 here";
            self.add(6, "TLS", inside.into(), vec![("Inside", hidden.into())]);
            self.is(says.title);
            return Some(());
        }
        let text = String::from_utf8_lossy(data);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut lines = head.lines();
        let first = lines.next().unwrap_or_default();
        let request = first.split(' ').nth(2).is_some_and(|v| v.starts_with("HTTP/"));
        if !udp && (request || first.starts_with("HTTP/")) {
            let mut fields = vec![(if request { "Request" } else { "Answer" }, first.to_string())];
            fields.extend(lines.filter(|l| l.contains(": ")).map(|l| ("Header", l.to_string())));
            if !body.is_empty() {
                fields.push(("Body", body.trim_end().to_string()));
            }
            self.add(7, "HTTP", first.to_string(), fields);
            let short = if request { first.rsplit_once(' ')?.0 } else { first.split_once(' ')?.1 };
            self.is(format!("HTTP {short}"));
            return Some(());
        }
        let printable = data.iter().all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace());
        let mut fields = vec![("Size", format!("{} bytes", data.len()))];
        if printable {
            fields.push(("Text", text.trim_end().to_string()));
        }
        self.add(7, "Data", format!("{} bytes", data.len()), fields);
        if !udp {
            self.is("TCP data".into());
        }
        Some(())
    }

    fn dns(&mut self, b: &[u8]) -> Option<()> {
        let answers = b.get(2)? & 0x80 != 0;
        let (mut name, mut at) = (String::new(), 12);
        while let Some(length) = b.get(at).copied().filter(|l| *l != 0) {
            let part = b.get(at + 1..at + 1 + usize::from(length))?;
            name += &format!("{}.", String::from_utf8_lossy(part));
            at += 1 + usize::from(length);
        }
        let kind = match u16_at(b, at + 1)? {
            1 => "A".into(),
            28 => "AAAA".into(),
            12 => "PTR".into(),
            k => format!("type {k}"),
        };
        let verb = if answers { "answer" } else { "question" };
        let fields = vec![("Says", verb.into()), ("Name", name.clone()), ("Record", kind.clone())];
        self.add(7, "DNS", format!("{verb} about {name} {kind}"), fields);
        self.is(format!("DNS {verb} {name}"));
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: String = text.split_whitespace().collect();
        (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap()).collect()
    }

    const MACS: &str = "022b908821e6 0203dfc4a0a1";

    fn tcp(flags: &str, data: &str) -> Packet {
        let data: String = data.bytes().map(|b| format!("{b:02x}")).collect();
        let length = 40 + data.len() / 2;
        Packet::read(&hex(&format!(
            "{MACS} 0800 4500{length:04x}000140003f060000 0a5a0102 0a5a0202 \
             c0de0050 00000001 00000002 50{flags}ffff00000000 {data}"
        )))
    }

    fn show(p: &Packet) -> Vec<String> {
        p.layers.iter().map(|l| format!("{} {}: {}", l.osi, l.protocol, l.summary)).collect()
    }

    #[test]
    fn a_tag_and_a_spanning_tree_message_are_read() {
        let bytes = |hex: &str| -> Vec<u8> {
            let hex: Vec<char> = hex.chars().filter(|c| !c.is_whitespace()).collect();
            hex.chunks(2).map(|c| u8::from_str_radix(&c.iter().collect::<String>(), 16).unwrap()).collect()
        };
        // Like one recorded in the VLAN example, on a cable away from the root.
        let hello = "0180c2000000 02ebacf5d01d 0026 424203 0000 00 00 01 1000 0213d9aaab9a 00000002 \
                     8000 0213d9aaab9b 8002 0100 0600 0100 0400";
        let p = Packet::read(&bytes(hello));
        assert_eq!((p.title.as_str(), p.housekeeping), ("STP I know the root", true));
        let stp = p.layers.last().unwrap();
        assert_eq!(
            (stp.osi, stp.summary.as_str()),
            (2, "The root is 4096 02:13:d9:aa:ab:9a, 2 away from me")
        );
        assert!(stp.fields.iter().any(|f| f.name == "Flag"));
        assert!(p.identity.is_empty(), "a switch does not pass it on");

        let arp = "0001 0800 0604 0001 020000000001 0a5a0a02 000000000000 0a5a0a03";
        let plain = Packet::read(&bytes(&format!("ffffffffffff 020000000001 0806 {arp}")));
        let tagged = Packet::read(&bytes(&format!("ffffffffffff 020000000001 8100 600a 0806 {arp}")));
        assert_eq!((&tagged.title, &tagged.identity), (&plain.title, &plain.identity));
        assert_eq!(tagged.layers[1].summary, "VLAN 10");
        assert_eq!(tagged.layers[1].fields[1].value, "3 of 7");
    }

    #[test]
    fn a_ping_has_two_layers_and_a_message() {
        let p = Packet::read(&hex(&format!(
            "{MACS} 0800 4500001d000140004001f000 0a5a0102 0a5a0202 0800 abcd 10e7 0001 ff"
        )));
        assert_eq!(p.title, "ICMP echo request");
        assert_eq!(
            show(&p),
            [
                "2 Ethernet: 02:03:df:c4:a0:a1 → 02:2b:90:88:21:e6",
                "3 IPv4: 10.90.1.2 → 10.90.2.2, TTL 64",
                "3 ICMP: echo request, number 1",
            ]
        );
        assert!(!p.housekeeping);
    }

    #[test]
    fn a_web_page_is_asked_for_after_a_handshake() {
        assert_eq!(tcp("02", "").title, "TCP SYN");
        assert!(show(&tcp("12", ""))[2].ends_with("SYN ACK: agrees to a connection"));
        assert!(show(&tcp("14", ""))[2].ends_with("RST ACK: refuses or breaks off"));
        let asks = tcp("18", "GET /x HTTP/1.1\r\nHost: web\r\n\r\n");
        assert_eq!(asks.title, "HTTP GET /x");
        assert_eq!(asks.layer(7).next().unwrap().fields[1].value, "Host: web");
        let answers = tcp("18", "HTTP/1.1 200 OK\r\nServer: Caddy\r\n\r\nThis is web.\n");
        assert_eq!(answers.title, "HTTP 200 OK");
        assert_eq!(answers.layer(7).next().unwrap().fields.last().unwrap().value, "This is web.");
        assert_eq!(tcp("18", "\u{1}\u{2}").layer(7).next().unwrap().summary, "2 bytes");
    }

    #[test]
    fn each_ip_version_finds_a_neighbour_in_its_own_layer() {
        let arp = Packet::read(&hex(
            "ffffffffffff 0203dfc4a0a1 0806 0001 0800 0604 0001 0203dfc4a0a1 0a5a0102 000000000000 0a5a0101",
        ));
        assert_eq!(arp.title, "ARP who has 10.90.1.1?");
        assert_eq!(arp.layers.last().unwrap().osi, 2);
        assert!(show(&arp)[0].ends_with("(everyone)"), "{arp:?}");
        let ask = "3333ff000001 0203dfc4a0a1 86dd 60000000 0020 3a ff 20010db8009100000000000000000002 \
                   ff0200000000000000000001ff000001 8700 0000 00000000 20010db8009100000000000000000001 \
                   0101 0203dfc4a0a1";
        let nd = Packet::read(&hex(ask));
        assert_eq!(nd.title, "ICMPv6 who has 2001:db8:91::1?");
        assert_eq!(nd.layers.last().unwrap().osi, 3);
        assert!(!nd.housekeeping);
        let itself = ask.replacen("20010db8009100000000000000000002", &"0".repeat(32), 1);
        assert!(Packet::read(&hex(&itself)).housekeeping, "nobody asked for that");
    }

    #[test]
    fn a_packet_is_the_same_after_a_router_and_after_nat() {
        let on = |ttl: &str, from: &str, sum: &str| {
            Packet::read(&hex(&format!(
                "{MACS} 0800 4500001c00014000{ttl}110000 {from} 0a5a0202 c0de0035 0008{sum}"
            )))
        };
        let sent = on("40", "0a5a0102", "1111");
        assert_eq!(sent.identity, on("3f", "0a5a0102", "1111").identity);
        assert_eq!(sent.identity, on("3f", "c0a80001", "2222").identity);
        assert_ne!(tcp("02", "").identity, tcp("12", "").identity);
    }

    #[test]
    fn what_is_cut_off_or_unknown_is_read_as_far_as_it_goes() {
        let whole =
            hex(&format!("{MACS} 0800 4500001d000140004001f000 0a5a0102 0a5a0202 0800 abcd 10e7 0001 ff"));
        for length in 0..whole.len() {
            Packet::read(&whole[..length]);
        }
        assert_eq!(Packet::read(&whole[..34]).layers.len(), 2);
        assert_eq!(Packet::read(&hex(&format!("{MACS} 1234 00"))).title, "type 0x1234");
    }

    #[test]
    fn an_error_says_which_packet_it_is_about() {
        let inner = "4500001c0001400001110000 0a5a0102 0a5a0202 c0de829a 00080000";
        let p = Packet::read(&hex(&format!(
            "{MACS} 0800 4500003800014000400100000a5a0101 0a5a0102 0b00 0000 00000000 {inner}"
        )));
        assert_eq!(p.title, "ICMP time exceeded");
        assert_eq!(p.layers[2].summary, "time exceeded, about a packet to 10.90.2.2");
    }
}

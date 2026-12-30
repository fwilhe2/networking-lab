// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! From frames seen in many places to the way each packet took.
//!
//! A frame is seen where it leaves and again where it arrives. All nodes share one clock, so
//! the order is real. Nothing is filled in: a packet nobody saw arrive did not arrive.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::packet::Packet;
use crate::topology::Family;

/// A packet that has not gone on after this long is not the one seen now.
const SAME: u64 = 5_000_000;

/// More than anyone looks at. Someone measuring speed would fill the memory.
pub const MAX_FRAMES: usize = 5000;

/// Bytes seen at one interface. With no bytes it only introduces the interface, which may be
/// silent, or unplugged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub node: String,
    pub link: String,
    /// The interface's own MAC address, which tells what leaves from what arrives. Of a router
    /// that shares an address with others, the shared one if the frame has it.
    pub mac: [u8; 6],
    /// Whether it left there, where the MAC address cannot tell.
    pub sent: Option<bool>,
    /// A switch, which passes on the frames of others.
    pub switch: bool,
    /// Microseconds since 1970.
    pub at: u64,
    /// How long it was. `bytes` may be cut off.
    pub length: usize,
    pub bytes: Vec<u8>,
}

impl Frame {
    fn leaves(&self) -> bool {
        self.sent.unwrap_or(self.bytes.get(6..12) == Some(&self.mac))
    }

    /// A switch that does not know a device yet sends its frames everywhere. Others drop them.
    fn is_for_me(&self) -> bool {
        self.switch
            || self.bytes.first().is_some_and(|b| b & 1 == 1)
            || self.bytes.get(..6) == Some(&self.mac)
    }
}

/// A packet on one link.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hop {
    pub link: String,
    /// None when it came from outside the lab.
    pub from: Option<String>,
    /// Those that got it.
    pub to: Vec<String>,
    /// Those it was not for. A switch that does not know where someone is asks at every port.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
    /// The hop that brought it to `from`, as an index. Several come after the same one where a
    /// switch passed it on to more than one port.
    pub after: Option<usize>,
    /// Microseconds since 1970.
    pub at: u64,
    pub length: usize,
    pub packet: Packet,
    #[serde(skip)]
    bytes: Vec<u8>,
}

impl Hop {
    pub fn is_lost(&self) -> bool {
        self.to.is_empty() && self.ignored.is_empty()
    }
}

/// One packet from where it was made to where it ended.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Journey {
    pub title: String,
    pub family: Option<Family>,
    pub housekeeping: bool,
    pub hops: Vec<Hop>,
}

impl Journey {
    /// `pc1 → r1 → srv`, for a list. Where a switch passed it on to several they are together. It
    /// ends in ✗ when nobody got it.
    pub fn way(&self) -> String {
        let mut steps: Vec<Vec<&Hop>> = Vec::new();
        let mut depth: Vec<usize> = Vec::new();
        for hop in &self.hops {
            let d = hop.after.map_or(0, |a| depth[a] + 1);
            depth.push(d);
            steps.resize_with(steps.len().max(d + 1), Vec::new);
            steps[d].push(hop);
        }
        // Those that only threw it away say nothing about whether it arrived.
        while steps.len() > 1
            && steps.last().is_some_and(|s| s.iter().all(|h| h.to.is_empty() && !h.is_lost()))
        {
            steps.pop();
        }
        fn all<'h>(names: impl Iterator<Item = &'h String>) -> String {
            let mut once: Vec<&str> = Vec::new();
            for name in names.map(String::as_str) {
                if !once.contains(&name) {
                    once.push(name);
                }
            }
            if once.is_empty() { "✗".into() } else { once.join(", ") }
        }
        let first = self.hops.first().and_then(|h| h.from.clone());
        let mut out = vec![first.unwrap_or("outside".into())];
        for (n, step) in steps.iter().enumerate() {
            out.push(match (&step[..], steps.get(n + 1)) {
                // Of several that got it, the one that passed it on.
                ([_], Some(next)) => all(next.iter().filter_map(|h| h.from.as_ref())),
                _ => all(step.iter().flat_map(|h| &h.to)),
            });
        }
        out.join(" → ")
    }

    /// `pc1 → r1`, one hop of it.
    pub fn leg(&self, nth: usize) -> String {
        let Some(hop) = self.hops.get(nth) else { return String::new() };
        let to = match () {
            _ if hop.is_lost() => "✗".into(),
            _ if hop.to.is_empty() => format!("{} (not for them)", hop.ignored.join(", ")),
            _ => hop.to.join(", "),
        };
        format!("{} → {to}", hop.from.as_deref().unwrap_or("outside"))
    }

    /// Those that left the same node at the same time, this one included.
    pub fn beside(&self, nth: usize) -> impl Iterator<Item = &Hop> {
        let me = &self.hops[nth];
        let same = move |n: usize, h: &Hop| {
            n == nth || me.after.is_some() && h.after == me.after && h.from == me.from
        };
        self.hops.iter().enumerate().filter(move |(n, h)| same(*n, h)).map(|(_, h)| h)
    }
}

/// What was seen since someone started to look.
#[derive(Clone, Debug, Default)]
pub struct Traffic {
    frames: Vec<Frame>,
    /// The addresses of the lab's own interfaces.
    ours: BTreeSet<[u8; 6]>,
}

impl Traffic {
    /// Whether there was room for it.
    pub fn add(&mut self, frame: Frame) -> bool {
        self.ours.insert(frame.mac);
        let room = !self.is_full();
        if room && !frame.bytes.is_empty() {
            self.frames.push(frame);
        }
        room
    }

    pub fn is_full(&self) -> bool {
        self.frames.len() >= MAX_FRAMES
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// In the order they set out. `outside` says whether a link leads out of the lab.
    ///
    /// The engine's bridge is on every link too. What it says and hears is not a loss, and on a
    /// link that leads nowhere it is housekeeping.
    pub fn journeys(&self, outside: impl Fn(&str) -> bool) -> Vec<Journey> {
        let mut frames: Vec<&Frame> = self.frames.iter().collect();
        frames.sort_by_key(|f| (f.at, !f.leaves()));
        let mut out: Vec<Journey> = Vec::new();
        for moment in frames.chunk_by(|a, b| a.at == b.at) {
            let mut left = moment.to_vec();
            while !left.is_empty() {
                // The clock does not tell the order within a moment, but the packets do.
                let next = match left[..] {
                    [_] => None,
                    _ => left.iter().position(|f| self.follow(&mut out, f, &outside, false)),
                };
                let next = next.unwrap_or_else(|| {
                    let first = first(&left);
                    self.follow(&mut out, left[first], &outside, true);
                    first
                });
                left.remove(next);
            }
        }
        out
    }

    /// Adds a frame to the journey it belongs to. Whether it did: only `anew` may start one.
    fn follow(&self, out: &mut Vec<Journey>, f: &Frame, outside: &impl Fn(&str) -> bool, anew: bool) -> bool {
        if !f.leaves() && !f.is_for_me() {
            ignore(out, f);
            return true;
        }
        if !f.leaves() {
            return arrive(out, f, outside(&f.link), anew);
        }
        let to = <[u8; 6]>::try_from(&f.bytes[..6]).expect("it has a sender, which comes after");
        let stranger = to[0] & 1 == 0 && !self.ours.contains(&to);
        leave(out, f, stranger, outside(&f.link), anew)
    }
}

/// Of frames of one moment that follow nothing seen before, one that nothing among them precedes.
fn first(frames: &[&Frame]) -> usize {
    let identity = |f: &Frame| Packet::read(&f.bytes).identity;
    let passed_on = |f: &Frame| {
        let own = identity(f);
        let mut came = frames.iter().filter(|o| !o.leaves() && o.node == f.node);
        !own.is_empty() && came.any(|o| identity(o) == own)
    };
    frames.iter().position(|f| f.leaves() && !passed_on(f)).unwrap_or(0)
}

fn hop(f: &Frame, from: Option<String>, to: Vec<String>) -> Hop {
    let packet = Packet::read(&f.bytes);
    Hop {
        link: f.link.clone(),
        from,
        to,
        ignored: Vec::new(),
        after: None,
        at: f.at,
        length: f.length,
        packet,
        bytes: f.bytes.clone(),
    }
}

fn start(out: &mut Vec<Journey>, hop: Hop) {
    let Packet { title, family, housekeeping, .. } = hop.packet.clone();
    out.push(Journey { title, family, housekeeping, hops: vec![hop] });
}

/// `stranger` when it is for none of us. On a link that leads out, a group is not only us.
fn leave(out: &mut Vec<Journey>, f: &Frame, stranger: bool, outside: bool, anew: bool) -> bool {
    let away = stranger || outside && f.bytes[0] & 1 == 1;
    let to = if away { vec!["outside".to_string()] } else { Vec::new() };
    let mut next = hop(f, Some(f.node.clone()), to);
    next.packet.housekeeping |= stranger && !outside;
    // The hop that brought it here. A switch passes on more than one copy, but one to a port.
    let brought = |j: &Journey| {
        let at = j.hops.iter().rposition(|h| {
            h.to.contains(&f.node)
                && f.at.saturating_sub(h.at) < SAME
                && !h.packet.identity.is_empty()
                && h.packet.identity == next.packet.identity
        })?;
        let went = |h: &Hop| h.after == Some(at) && (h.link == f.link || !f.switch);
        (!j.hops.iter().any(went)).then_some(at)
    };
    let mut recent = out.iter_mut().rev().take_while(|j| f.at.saturating_sub(j.hops[0].at) < 2 * SAME);
    match recent.find_map(|j| brought(j).map(|at| (j, at))) {
        Some((j, at)) => {
            compare(&j.hops[at].packet, &mut next.packet);
            next.after = Some(at);
            j.hops.push(next);
            true
        }
        None if anew => {
            start(out, next);
            true
        }
        None => false,
    }
}

/// It came by and was for someone else. Only what a switch of the lab sent is worth a word: the
/// engine's bridge does so too, and is not part of the network.
fn ignore(out: &mut [Journey], f: &Frame) {
    let hops = out.iter_mut().rev().flat_map(|j| j.hops.iter_mut().rev());
    let sent = hops
        .take_while(|h| f.at.saturating_sub(h.at) < SAME)
        .find(|h| h.link == f.link && h.bytes == f.bytes);
    if let Some(h) = sent.filter(|h| h.after.is_some() && h.to.is_empty() && !h.ignored.contains(&f.node)) {
        h.ignored.push(f.node.clone());
    }
}

fn arrive(out: &mut Vec<Journey>, f: &Frame, outside: bool, anew: bool) -> bool {
    let hops = out.iter_mut().rev().flat_map(|j| j.hops.iter_mut().rev());
    let sent = hops.take_while(|h| f.at.saturating_sub(h.at) < SAME).find(|h| {
        h.link == f.link && h.bytes == f.bytes && !h.to.contains(&f.node) && h.from.as_ref() != Some(&f.node)
    });
    match sent {
        Some(h) => {
            // Another node of the lab on a link that leads out.
            h.to.retain(|t| t != "outside");
            h.to.push(f.node.clone());
            true
        }
        None if anew => {
            let mut first = hop(f, None, vec![f.node.clone()]);
            first.packet.housekeeping |= !outside;
            start(out, first);
            true
        }
        None => false,
    }
}

/// Notes what a node changed before it passed the packet on.
fn compare(before: &Packet, now: &mut Packet) {
    for new in &mut now.layers {
        let Some(old) = before.layers.iter().find(|l| l.protocol == new.protocol) else {
            new.added = true;
            continue;
        };
        for (was, is) in old.fields.iter().zip(&mut new.fields) {
            is.was = (was.name == is.name && was.value != is.value).then(|| was.value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const R_LEFT: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const R_RIGHT: [u8; 6] = [2, 0, 0, 0, 0, 3];
    const SRV: [u8; 6] = [2, 0, 0, 0, 0, 4];

    #[test]
    fn a_shared_mac_address_is_whoever_sends_with_it() {
        const SHARED: [u8; 6] = [0, 0, 0x5e, 0, 1, 10];
        let mut t = Traffic::default();
        let says = [&[1, 0, 0x5e, 0, 0, 18][..], &SHARED, &[8, 0], &[0x45; 30]].concat();
        let on = |node: &str, sent| Frame { sent: Some(sent), ..seen(node, "a", SHARED, 5, &says) };
        // The one that stands by hears it, although the sender's address could be its own.
        for f in [on("r2", false), on("r1", true), seen("pc", "a", PC, 5, &says)] {
            t.add(f);
        }
        assert_eq!(t.journeys(|_| false).iter().map(Journey::way).collect::<Vec<_>>(), ["r1 → r2, pc"]);
        // And what a host sends there arrives.
        let ping = ping(PC, SHARED, 64, 1);
        let mut t = Traffic::default();
        t.add(seen("pc", "a", PC, 5, &ping));
        t.add(Frame { sent: Some(false), ..seen("r1", "a", SHARED, 6, &ping) });
        assert_eq!(t.journeys(|_| false).iter().map(Journey::way).collect::<Vec<_>>(), ["pc → r1"]);
    }

    /// An echo request from 10.0.1.2 to 10.0.2.2.
    fn ping(from: [u8; 6], to: [u8; 6], ttl: u8, number: u8) -> Vec<u8> {
        let ip = [0x45, 0, 0, 28, 0, 1, 0x40, 0, ttl, 1, 0, 0, 10, 0, 1, 2, 10, 0, 2, 2];
        [&to[..], &from, &[8, 0], &ip, &[8, 0, 0, 0, 0, 7, 0, number]].concat()
    }

    fn seen(node: &str, link: &str, mac: [u8; 6], at: u64, bytes: &[u8]) -> Frame {
        let (node, link, bytes) = (node.into(), link.into(), bytes.to_vec());
        Frame { node, link, mac, sent: None, switch: false, at, length: bytes.len(), bytes }
    }

    fn journeys(frames: Vec<Frame>) -> Vec<Journey> {
        let mut t = Traffic::default();
        for mac in [PC, R_LEFT, R_RIGHT, SRV] {
            t.add(seen("", "", mac, 0, &[]));
        }
        assert!(t.is_empty() && frames.into_iter().all(|f| t.add(f)));
        t.journeys(|link| link == "out")
    }

    fn crossing(at: u64, number: u8) -> Vec<Frame> {
        let (one, two) = (ping(PC, R_LEFT, 64, number), ping(R_RIGHT, SRV, 63, number));
        // As they come in: each node speaks for itself, and not in turn.
        vec![
            seen("srv", "b", SRV, at + 9, &two),
            seen("r1", "a", R_LEFT, at + 3, &one),
            seen("r1", "b", R_RIGHT, at + 6, &two),
            seen("pc1", "a", PC, at, &one),
        ]
    }

    #[test]
    fn a_packet_seen_in_four_places_is_one_journey() {
        let found = journeys([crossing(100, 1), crossing(200, 2)].concat());
        let ways: Vec<_> = found.iter().map(|j| j.way()).collect();
        assert_eq!(ways, ["pc1 → r1 → srv"; 2]);
        assert_eq!(found[0].title, "ICMP echo request");
    }

    /// A fast machine passes a packet on within the microsecond that clocks count.
    #[test]
    fn a_packet_that_crosses_within_a_microsecond_is_one_journey() {
        for (tick, start) in [4, 7, 10].into_iter().flat_map(|tick| (0..tick).map(move |s| (tick, s))) {
            let mut frames = [crossing(start, 1), crossing(start, 2)].concat();
            frames.iter_mut().for_each(|f| f.at /= tick);
            for _ in 0..frames.len() {
                frames.rotate_left(1);
                let found = journeys(frames.clone());
                let ways: Vec<_> = found.iter().map(|j| j.way()).collect();
                assert_eq!(ways, ["pc1 → r1 → srv"; 2], "tick {tick}, start {start}");
            }
        }
    }

    #[test]
    fn a_router_changes_the_macs_and_the_ttl_and_nothing_else() {
        let found = journeys(crossing(100, 1));
        let second = &found[0].hops[1].packet;
        let changed: Vec<String> = second
            .layers
            .iter()
            .flat_map(|l| l.fields.iter().map(move |f| (l, f)))
            .filter_map(|(l, f)| {
                Some(format!("{} {}: {} to {}", l.protocol, f.name, f.was.as_ref()?, f.value))
            })
            .collect();
        assert_eq!(
            changed,
            [
                "Ethernet From: 02:00:00:00:00:01 to 02:00:00:00:00:03",
                "Ethernet To: 02:00:00:00:00:02 to 02:00:00:00:00:04",
                "IPv4 TTL: 64 to 63",
            ]
        );
    }

    #[test]
    fn a_packet_nobody_got_ends_on_the_cable() {
        let mut frames = crossing(100, 1);
        frames.remove(0);
        assert_eq!(journeys(frames)[0].way(), "pc1 → r1 → ✗");
    }

    #[test]
    fn a_packet_sent_twice_is_two_journeys() {
        let lost = ping(PC, R_LEFT, 64, 1);
        let frames = vec![seen("pc1", "a", PC, 1, &lost), seen("pc1", "a", PC, 2, &lost)];
        assert_eq!(journeys(frames).len(), 2);
    }

    #[test]
    fn what_a_switch_sends_everywhere_is_only_got_by_the_one_it_is_for() {
        let sent = ping(PC, SRV, 64, 1);
        let other = [2, 0, 0, 0, 0, 9];
        let everyone = ping(PC, [0xff; 6], 64, 2);
        let mut frames = Vec::new();
        for (at, bytes) in [(1, &sent), (10, &everyone)] {
            frames.push(seen("pc1", "sw", PC, at, bytes));
            frames.push(seen("other", "sw", other, at + 1, bytes));
            frames.push(seen("srv", "sw", SRV, at + 2, bytes));
        }
        let ways: Vec<_> = journeys(frames).iter().map(|j| j.way()).collect();
        assert_eq!(ways, ["pc1 → srv", "pc1 → other, srv"]);
    }

    /// A frame at a port of a switch, which has nothing to do with its own MAC address.
    fn port(node: &str, link: &str, sent: bool, at: u64, bytes: &[u8]) -> Frame {
        Frame {
            sent: Some(sent),
            switch: true,
            ..seen(node, link, [2, 0, 0, 0, 1, link.len() as u8], at, bytes)
        }
    }

    /// The same in a VLAN, as it is on a trunk.
    fn tagged(bytes: &[u8], vlan: u8) -> Vec<u8> {
        [&bytes[..12], &[0x81, 0, 0, vlan], &bytes[12..]].concat()
    }

    /// pc1 on sw1, which has two trunks to sw2, where srv is, and a port to other.
    fn flood(bytes: &[u8]) -> Vec<Journey> {
        let on = tagged(bytes, 10);
        journeys(vec![
            seen("pc1", "a", PC, 1, bytes),
            port("sw1", "a", false, 2, bytes),
            port("sw1", "up", true, 3, &on),
            port("sw1", "up2", true, 3, &on),
            port("sw1", "other", true, 3, bytes),
            port("sw2", "up", false, 4, &on),
            port("sw2", "up2", false, 4, &on),
            seen("other", "other", [2, 0, 0, 0, 0, 9], 4, bytes),
            port("sw2", "srv", true, 5, bytes),
            seen("srv", "srv", SRV, 6, bytes),
        ])
    }

    #[test]
    fn a_broadcast_spreads_through_switches_and_is_one_journey() {
        let found = flood(&ping(PC, [0xff; 6], 64, 1));
        assert_eq!(found.iter().map(|j| j.way()).collect::<Vec<_>>(), ["pc1 → sw1 → sw2, other → srv"]);
        assert_eq!(found[0].beside(1).count(), 3, "sw1 passes it on to three ports at once");
        assert_eq!(found[0].beside(0).count(), 1);
    }

    #[test]
    fn a_frame_for_someone_the_switch_does_not_know_goes_everywhere_and_is_ignored() {
        let found = flood(&ping(PC, SRV, 64, 1));
        assert_eq!(found.iter().map(|j| j.way()).collect::<Vec<_>>(), ["pc1 → sw1 → sw2 → srv"]);
        let there = found[0].hops.iter().find(|h| h.link == "other").unwrap();
        assert!(!there.is_lost() && there.to.is_empty() && there.ignored == ["other"]);
    }

    #[test]
    fn a_tag_is_put_on_and_nothing_else_changes() {
        let found = flood(&ping(PC, SRV, 64, 1));
        let on: Vec<_> =
            found[0].hops[1].packet.layers.iter().map(|l| (l.protocol.as_str(), l.added)).collect();
        assert_eq!(on, [("Ethernet", false), ("802.1Q", true), ("IPv4", false), ("ICMP", false)]);
        let srv = found[0].hops.iter().find(|h| h.link == "srv").unwrap();
        assert!(srv.packet.layers.iter().all(|l| l.protocol != "802.1Q"));
        let changed =
            found[0].hops[1].packet.layers.iter().flat_map(|l| &l.fields).filter(|f| f.was.is_some());
        assert_eq!(changed.map(|f| f.name).collect::<Vec<_>>(), ["Carries"]);
    }

    #[test]
    fn the_outside_is_not_a_loss() {
        const BRIDGE: [u8; 6] = [0x96, 0, 0, 0, 0, 1];
        for (link, housekeeping) in [("out", false), ("a", true)] {
            let out = ping(PC, BRIDGE, 64, 1);
            let back = ping(BRIDGE, PC, 60, 2);
            let found = journeys(vec![seen("pc1", link, PC, 1, &out), seen("pc1", link, PC, 5, &back)]);
            assert_eq!(found.iter().map(|j| j.way()).collect::<Vec<_>>(), ["pc1 → outside", "outside → pc1"]);
            assert!(found.iter().all(|j| j.housekeeping == housekeeping), "{link}");
        }
        let unplugged = journeys(vec![seen("r1", "out", R_LEFT, 1, &ping(R_LEFT, SRV, 64, 1))]);
        assert_eq!(unplugged[0].way(), "r1 → ✗", "it is ours, and did not get it");
    }

    #[test]
    fn there_is_an_end_to_what_is_kept() {
        let mut t = Traffic::default();
        let frame = seen("pc1", "a", PC, 1, &ping(PC, R_LEFT, 64, 1));
        assert_eq!((0..MAX_FRAMES + 5).filter(|_| t.add(frame.clone())).count(), MAX_FRAMES);
        assert!(t.is_full());
    }
}

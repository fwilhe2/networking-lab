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
    /// The interface's own MAC address, which tells what leaves from what arrives.
    pub mac: [u8; 6],
    /// Microseconds since 1970.
    pub at: u64,
    /// How long it was. `bytes` may be cut off.
    pub length: usize,
    pub bytes: Vec<u8>,
}

impl Frame {
    fn leaves(&self) -> bool {
        self.bytes.get(6..12) == Some(&self.mac)
    }

    /// A switch that does not know a device yet sends its frames everywhere. Others drop them.
    fn is_for_me(&self) -> bool {
        self.bytes.first().is_some_and(|b| b & 1 == 1) || self.bytes.get(..6) == Some(&self.mac)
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
    /// Microseconds since 1970.
    pub at: u64,
    pub length: usize,
    pub packet: Packet,
    #[serde(skip)]
    bytes: Vec<u8>,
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
    /// The nodes it passed, with the last ones together. None is the outside.
    pub fn stops(&self) -> Vec<Option<&str>> {
        let last = self.hops.last().map(|h| h.to.iter().map(|n| Some(n.as_str())).collect::<Vec<_>>());
        let from = self.hops.iter().map(|h| h.from.as_deref());
        from.chain(last.unwrap_or_default()).collect()
    }

    /// `pc1 → r1 → srv`, for a list. It ends in ✗ when nobody got it.
    pub fn way(&self) -> String {
        words(&self.hops)
    }

    /// `pc1 → r1`, one hop of it.
    pub fn leg(&self, nth: usize) -> String {
        words(self.hops.get(nth..=nth).unwrap_or_default())
    }
}

fn words(hops: &[Hop]) -> String {
    let mut out: Vec<String> = hops.iter().map(|h| h.from.clone().unwrap_or("outside".into())).collect();
    if let Some(last) = hops.last() {
        out.push(if last.to.is_empty() { "✗".into() } else { last.to.join(", ") });
    }
    out.join(" → ")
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
        frames.retain(|f| f.leaves() || f.is_for_me());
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
    Hop { link: f.link.clone(), from, to, at: f.at, length: f.length, packet, bytes: f.bytes.clone() }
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
    let goes_on = |j: &&mut Journey| {
        let last = j.hops.last().expect("a journey has a hop");
        last.to.contains(&f.node)
            && f.at - last.at < SAME
            && !last.packet.identity.is_empty()
            && last.packet.identity == next.packet.identity
    };
    match out.iter_mut().rev().take_while(|j| f.at.saturating_sub(j.hops[0].at) < 2 * SAME).find(goes_on) {
        Some(j) => {
            compare(&j.hops.last().expect("a journey has a hop").packet, &mut next.packet);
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
    for (old, new) in before.layers.iter().zip(&mut now.layers) {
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

    /// An echo request from 10.0.1.2 to 10.0.2.2.
    fn ping(from: [u8; 6], to: [u8; 6], ttl: u8, number: u8) -> Vec<u8> {
        let ip = [0x45, 0, 0, 28, 0, 1, 0x40, 0, ttl, 1, 0, 0, 10, 0, 1, 2, 10, 0, 2, 2];
        [&to[..], &from, &[8, 0], &ip, &[8, 0, 0, 0, 0, 7, 0, number]].concat()
    }

    fn seen(node: &str, link: &str, mac: [u8; 6], at: u64, bytes: &[u8]) -> Frame {
        Frame { node: node.into(), link: link.into(), mac, at, length: bytes.len(), bytes: bytes.to_vec() }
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
        assert_eq!(found[0].stops(), [Some("pc1"), Some("r1"), Some("srv")]);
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

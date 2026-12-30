// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shows again what was captured, one hop after the other and slow enough to watch.
//!
//! In a lab a packet crosses a cable in microseconds. The order is the real one, only the time is
//! stretched. Nothing here makes up a packet.

use networking_lab_core::Journey;

/// How long a hop takes to watch, in seconds, for each choice of speed.
pub const SPEEDS: [(&str, f64); 3] = [("Slow", 1.6), ("Normal", 0.8), ("Fast", 0.3)];

/// With more hops than this left to show, the rest goes by faster.
const BEHIND: usize = 40;

/// Where a packet is while it stands still: on the cable, not hidden behind a node.
const STILL: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    at: u64,
    journey: usize,
    hop: usize,
}

/// A packet on its way.
#[derive(Clone, Copy, Debug)]
pub struct Flying<'a> {
    pub journey: &'a Journey,
    pub hop: usize,
    /// From 0 at the sender to 1 at the receiver.
    pub progress: f64,
}

pub struct Player {
    all: Vec<Journey>,
    steps: Vec<Step>,
    now: Option<usize>,
    progress: f64,
    playing: bool,
    pub speed: usize,
    pub housekeeping: bool,
}

impl Default for Player {
    fn default() -> Player {
        Player {
            all: Vec::new(),
            steps: Vec::new(),
            now: None,
            progress: 0.0,
            playing: true,
            speed: 1,
            housekeeping: false,
        }
    }
}

impl Player {
    /// Forgets the packets, but not how they are to be shown.
    pub fn clear(&mut self) {
        *self = Player { speed: self.speed, housekeeping: self.housekeeping, ..Player::default() };
    }

    /// Takes what is known by now. What is being shown goes on.
    pub fn set(&mut self, all: Vec<Journey>) {
        let now = self.step().map(|s| (s.at, self.all[s.journey].hops[s.hop].link.clone()));
        self.all = all;
        self.arrange(now);
    }

    pub fn show_housekeeping(&mut self, on: bool) {
        let now = self.step().map(|s| (s.at, self.all[s.journey].hops[s.hop].link.clone()));
        self.housekeeping = on;
        self.arrange(now);
    }

    fn arrange(&mut self, now: Option<(u64, String)>) {
        let shown = self.all.iter().enumerate().filter(|(_, j)| self.housekeeping || !j.housekeeping);
        let hops = |(journey, j): (usize, &Journey)| {
            // Copies that leave a switch at once are shown at once.
            let first = |hop: usize| std::ptr::eq(j.beside(hop).next().expect("itself"), &j.hops[hop]);
            let step = |(hop, h): (usize, &networking_lab_core::Hop)| Step { at: h.at, journey, hop };
            j.hops.iter().enumerate().filter(|(n, _)| first(*n)).map(step).collect::<Vec<_>>()
        };
        self.steps = shown.flat_map(hops).collect();
        self.steps.sort_by_key(|s| s.at);
        self.now = now.and_then(|(at, link)| {
            let same = |s: &Step| s.at == at && self.all[s.journey].hops[s.hop].link == link;
            // Or what came before it, when it is not shown any more.
            self.steps.iter().position(same).or_else(|| self.steps.iter().rposition(|s| s.at <= at))
        });
        if self.now.is_none() {
            self.progress = 0.0;
        }
    }

    fn step(&self) -> Option<Step> {
        self.steps.get(self.now?).copied()
    }

    pub fn flying(&self) -> Option<Flying<'_>> {
        let s = self.step()?;
        Some(Flying { journey: &self.all[s.journey], hop: s.hop, progress: self.progress })
    }

    /// Those that are shown, with a number to go back to one.
    pub fn journeys(&self) -> impl DoubleEndedIterator<Item = (usize, &Journey)> {
        self.all.iter().enumerate().filter(|(_, j)| self.housekeeping || !j.housekeeping)
    }

    pub fn current(&self) -> Option<usize> {
        self.step().map(|s| s.journey)
    }

    /// Which hop of how many is shown.
    pub fn place(&self) -> (usize, usize) {
        (self.now.map_or(0, |n| n + 1), self.steps.len())
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    fn at_end(&self) -> bool {
        self.now.is_none_or(|n| n + 1 == self.steps.len()) && (self.progress >= 1.0 || self.steps.is_empty())
    }

    /// Whether time changes anything.
    pub fn moves(&self) -> bool {
        self.playing && !self.steps.is_empty() && !self.at_end()
    }

    /// Lets `seconds` go by. True when another hop is shown than before.
    pub fn tick(&mut self, seconds: f64) -> bool {
        if !self.moves() {
            return false;
        }
        let Some(now) = self.now else {
            (self.now, self.progress) = (Some(0), 0.0);
            return true;
        };
        let left = self.steps.len() - now;
        let hurry = (left as f64 / BEHIND as f64).max(1.0);
        self.progress += seconds * hurry / SPEEDS[self.speed].1;
        if self.progress < 1.0 {
            return false;
        }
        if now + 1 == self.steps.len() {
            self.progress = 1.0;
            return false;
        }
        (self.now, self.progress) = (Some(now + 1), 0.0);
        true
    }

    /// Plays on, or from the start when everything was shown.
    pub fn toggle(&mut self) {
        if self.playing && self.at_end() || !self.playing && self.now.is_none() {
            (self.now, self.progress, self.playing) = (None, 0.0, true);
        } else {
            self.playing = !self.playing;
        }
    }

    /// One hop on or back, and stays there.
    pub fn go(&mut self, by: isize) {
        let Some(last) = self.steps.len().checked_sub(1) else { return };
        let to = self.now.map_or(0, |n| n.saturating_add_signed(by).min(last));
        (self.now, self.progress, self.playing) = (Some(to), STILL, false);
    }

    /// Shows a packet again from where it set out.
    pub fn show(&mut self, journey: usize) {
        if let Some(first) = self.steps.iter().position(|s| s.journey == journey) {
            (self.now, self.progress, self.playing) = (Some(first), 0.0, true);
        }
    }

    /// Skips to the end, so that what comes next is new.
    pub fn catch_up(&mut self) {
        (self.now, self.progress, self.playing) = (self.steps.len().checked_sub(1), 1.0, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_core::{Frame, Traffic};

    /// Frames that go from node to node, each with its own number, at the given times.
    fn journeys(times: &[(u8, u64)]) -> Vec<Journey> {
        let mut t = Traffic::default();
        for (number, at) in times {
            let mac = [2, 0, 0, 0, 0, 1];
            let kind = if *number > 100 { [0x88, 0xcc] } else { [0x08, 0x06] };
            let arp = [&[0, 1, 8, 0, 6, 4, 0, 1][..], &mac, &[10, 0, 0, 1], &[0; 6], &[10, 0, 0, *number]];
            let bytes = [&[0xff; 6][..], &mac, &kind, &arp.concat()].concat();
            let length = bytes.len();
            t.add(Frame {
                node: "a".into(),
                link: "l".into(),
                mac,
                sent: None,
                switch: false,
                at: *at,
                length,
                bytes,
            });
        }
        t.journeys(|_| false)
    }

    #[test]
    fn what_was_captured_is_shown_in_its_order_and_then_it_waits() {
        let mut p = Player::default();
        assert!(!p.moves() && p.flying().is_none());
        p.set(journeys(&[(2, 20), (1, 10)]));
        assert!(p.moves() && p.tick(0.01));
        assert_eq!(p.flying().unwrap().journey.title, "ARP who has 10.0.0.1?");
        p.tick(0.4);
        assert_eq!(p.flying().unwrap().progress, 0.5);
        assert!(p.tick(0.5));
        assert_eq!(p.place(), (2, 2));
        p.tick(5.0);
        assert!(!p.moves() && p.is_playing(), "it waits for more");
        p.set(journeys(&[(2, 20), (1, 10), (3, 30)]));
        assert!(p.moves() && p.tick(0.1));
        assert_eq!(p.place(), (3, 3));
    }

    #[test]
    fn a_packet_that_is_heard_of_late_does_not_move_the_one_shown() {
        let mut p = Player::default();
        p.set(journeys(&[(1, 10), (3, 30)]));
        p.go(1);
        p.go(1);
        p.set(journeys(&[(1, 10), (2, 20), (3, 30)]));
        assert_eq!(p.place(), (3, 3));
        assert_eq!(p.flying().unwrap().journey.title, "ARP who has 10.0.0.3?");
    }

    #[test]
    fn copies_that_leave_a_switch_together_are_one_step() {
        let mut t = Traffic::default();
        let mac = [2, 0, 0, 0, 0, 1];
        let arp = [&[0, 1, 8, 0, 6, 4, 0, 1][..], &mac, &[10, 0, 0, 1], &[0; 6], &[10, 0, 0, 2]].concat();
        let bytes = [&[0xff; 6][..], &mac, &[8, 6], &arp].concat();
        let mut see = |node: &str, link: &str, sent, at| {
            let (node, link, bytes) = (node.into(), link.into(), bytes.clone());
            t.add(Frame { node, link, mac, sent, switch: sent.is_some(), at, length: bytes.len(), bytes });
        };
        see("pc1", "a", None, 1);
        see("sw", "a", Some(false), 2);
        see("sw", "b", Some(true), 3);
        see("sw", "c", Some(true), 4);
        let mut p = Player::default();
        p.set(t.journeys(|_| false));
        assert_eq!((p.journeys().count(), p.place().1), (1, 2));
        p.go(1);
        p.go(1);
        let f = p.flying().unwrap();
        assert_eq!(f.journey.beside(f.hop).count(), 2);
    }

    #[test]
    fn stepping_stands_still_on_the_cable() {
        let mut p = Player::default();
        p.go(1);
        assert!(p.flying().is_none());
        p.set(journeys(&[(1, 10), (2, 20)]));
        p.go(1);
        p.go(1);
        p.go(1);
        assert_eq!((p.place(), p.flying().unwrap().progress, p.moves()), ((2, 2), 0.5, false));
        p.go(-1);
        assert_eq!(p.place().0, 1);
        p.toggle();
        assert!(p.moves());
        p.show(1);
        assert_eq!((p.current(), p.flying().unwrap().progress), (Some(1), 0.0));
        p.catch_up();
        assert!(!p.moves());
        p.toggle();
        assert!(p.moves(), "from the start again");
    }

    #[test]
    fn housekeeping_is_there_for_those_who_want_it() {
        let mut p = Player::default();
        p.set(journeys(&[(1, 10), (101, 20), (2, 30)]));
        assert_eq!(p.journeys().count(), 2);
        p.go(1);
        p.go(1);
        p.show_housekeeping(true);
        assert_eq!((p.place(), p.journeys().count()), ((3, 3), 3));
    }

    #[test]
    fn a_long_queue_goes_by_faster() {
        let many: Vec<_> = (0..100).map(|n| (n, u64::from(n) + 1)).collect();
        let mut p = Player::default();
        p.set(journeys(&many));
        p.tick(0.0);
        p.tick(0.4);
        assert_eq!(p.place().0, 2, "in half the time");
    }
}

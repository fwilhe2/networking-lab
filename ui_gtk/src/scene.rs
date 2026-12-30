// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is where: the camera, what is under the pointer, and snapping. No widget, no colour.

use indexmap::IndexMap;
use ipnet::IpNet;
use networking_lab_core::layout::{self, GRID};
use networking_lab_core::{App, Hop, Link, LinkKind, Plan, Position, Topology};
use networking_lab_engine::Path;

/// Half the side of a node's tile.
pub const TILE: f64 = 28.0;
/// The dot cables are pulled from, seen from the middle of its node.
pub const PORT: (f64, f64) = (TILE, -TILE);
/// Half the size of a switch.
pub const SWITCH: (f64, f64) = (24.0, 14.0);
/// How near, in units of the drawing, counts as lined up.
const ALIGN: f64 = 7.0;

pub fn at(x: f64, y: f64) -> Position {
    Position { x, y }
}

/// Something in the drawing that can be pointed at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Node(String),
    Link(String),
}

/// What part of the drawing the window shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// What is in the middle of the window.
    pub middle: Position,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Camera {
        Camera { middle: at(0.0, 0.0), zoom: 1.0 }
    }
}

impl Camera {
    pub const ZOOM: std::ops::RangeInclusive<f64> = 0.25..=3.0;

    /// From pixels in a window of this size to the drawing.
    pub fn world(&self, size: (f64, f64), x: f64, y: f64) -> Position {
        at(self.middle.x + (x - size.0 / 2.0) / self.zoom, self.middle.y + (y - size.1 / 2.0) / self.zoom)
    }

    pub fn screen(&self, size: (f64, f64), p: Position) -> (f64, f64) {
        ((p.x - self.middle.x) * self.zoom + size.0 / 2.0, (p.y - self.middle.y) * self.zoom + size.1 / 2.0)
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.middle = at(self.middle.x - dx / self.zoom, self.middle.y - dy / self.zoom);
    }

    /// What is under the pointer stays under the pointer.
    pub fn zoom_at(&mut self, size: (f64, f64), x: f64, y: f64, zoom: f64) {
        let fixed = self.world(size, x, y);
        self.zoom = zoom.clamp(*Self::ZOOM.start(), *Self::ZOOM.end());
        let now = self.world(size, x, y);
        self.middle = at(self.middle.x + fixed.x - now.x, self.middle.y + fixed.y - now.y);
    }

    /// Everything in view, and small drawings not blown up.
    pub fn fit(size: (f64, f64), bounds: Option<(Position, Position)>) -> Camera {
        let Some((low, high)) = bounds else { return Camera::default() };
        let zoom = (size.0 / (high.x - low.x)).min(size.1 / (high.y - low.y));
        Camera {
            middle: at((low.x + high.x) / 2.0, (low.y + high.y) / 2.0),
            zoom: zoom.clamp(*Self::ZOOM.start(), 1.25),
        }
    }

    pub fn between(self, to: Camera, t: f64) -> Camera {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        Camera {
            middle: at(mix(self.middle.x, to.middle.x), mix(self.middle.y, to.middle.y)),
            zoom: mix(self.zoom, to.zoom),
        }
    }
}

/// A straight piece of the way packets take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub from: Position,
    pub to: Position,
    /// False where something in between did not answer, so that how they got there is not known.
    pub known: bool,
}

/// The document, read once and laid out.
pub struct Scene {
    pub topology: Topology,
    pub plan: Plan,
    pub places: IndexMap<String, Position>,
    /// In the order of `topology.links`.
    pub hubs: Vec<Position>,
}

impl Scene {
    pub fn new(app: &App) -> Scene {
        let topology = app.topology();
        let places = layout::arrange(&topology);
        let hubs = layout::hubs(&topology, &places);
        Scene { plan: app.plan(), topology, places, hubs }
    }

    /// Shows a node somewhere else, while it is being dragged.
    pub fn show_at(&mut self, node: &str, place: Position) {
        if let Some(p) = self.places.get_mut(node) {
            *p = place;
            self.hubs = layout::hubs(&self.topology, &self.places);
        }
    }

    pub fn has(&self, target: &Target) -> bool {
        match target {
            Target::Node(n) => self.places.contains_key(n),
            Target::Link(l) => self.link(l).is_some(),
        }
    }

    pub fn link(&self, name: &str) -> Option<&Link> {
        self.topology.links.iter().find(|l| l.name == name)
    }

    pub fn links(&self) -> impl Iterator<Item = (&Link, Position)> {
        self.topology.links.iter().zip(self.hubs.iter().copied())
    }

    /// The way of a path through the drawing, and the last node on it that is known.
    pub fn legs(&self, path: &Path) -> (Vec<Leg>, String) {
        let mut legs = Vec::new();
        let mut last = path.from.clone();
        for hop in &path.hops {
            let Some(node) = &hop.node else { continue };
            let (Some(from), Some(to)) = (self.places.get(&last), self.places.get(node)) else { continue };
            let hub = hop.link.as_ref().and_then(|l| self.links().find(|(link, _)| link.name == *l));
            match hub {
                Some((_, hub)) => {
                    legs.push(Leg { from: *from, to: hub, known: true });
                    legs.push(Leg { from: hub, to: *to, known: true });
                }
                None => legs.push(Leg { from: *from, to: *to, known: false }),
            }
            last.clone_from(node);
        }
        (legs, last)
    }

    /// The lines a hop follows: from the sender to the middle of the link, and on to each that
    /// got it. What comes from outside or goes there does so by the cloud.
    pub fn hop(&self, hop: &Hop) -> Option<(Leg, Vec<Leg>)> {
        let (_, hub) = self.links().find(|(l, _)| l.name == hop.link)?;
        let from = hop.from.as_ref().map_or(Some(hub), |n| self.places.get(n).copied())?;
        let on = hop.to.iter().chain(&hop.ignored).filter_map(|n| self.places.get(n));
        let on = on.map(|to| Leg { from: hub, to: *to, known: true }).collect();
        Some((Leg { from, to: hub, known: true }, on))
    }

    /// Where its packet is on the way from 0 to 1. More than one, if a switch gave it to many.
    pub fn flight(&self, hop: &Hop, progress: f64) -> Vec<Position> {
        let Some((first, on)) = self.hop(hop) else { return Vec::new() };
        let along =
            |l: &Leg, t: f64| at(l.from.x + (l.to.x - l.from.x) * t, l.from.y + (l.to.y - l.from.y) * t);
        // It starts and ends at the edge of a node, and not behind it.
        let t = 0.12 + progress.clamp(0.0, 1.0) * 0.76;
        match t < 0.5 || on.is_empty() {
            true => vec![along(&first, (t * 2.0).min(1.0))],
            false => on.iter().map(|l| along(l, t * 2.0 - 1.0)).collect(),
        }
    }

    /// The node whose dot is here.
    pub fn port_at(&self, p: Position) -> Option<&str> {
        let near = |q: &Position| (p.x - q.x - PORT.0).hypot(p.y - q.y - PORT.1) <= 13.0;
        self.places.iter().rev().find(|(_, q)| near(q)).map(|(n, _)| n.as_str())
    }

    pub fn target_at(&self, p: Position) -> Option<Target> {
        let on = |q: &Position| (p.x - q.x).abs() <= TILE + 4.0 && (p.y - q.y).abs() <= TILE + 4.0;
        if let Some((n, _)) = self.places.iter().rev().find(|(_, q)| on(q)) {
            return Some(Target::Node(n.clone()));
        }
        let near = |(link, hub): &(&Link, Position)| {
            let ends = link.members.iter().filter_map(|m| self.places.get(&m.node));
            let on_hub = (p.x - hub.x).abs() <= SWITCH.0 + 6.0 && (p.y - hub.y).abs() <= SWITCH.1 + 6.0;
            on_hub || ends.into_iter().any(|e| from_line(p, *hub, *e) <= 8.0)
        };
        self.links().find(near).map(|(l, _)| Target::Link(l.name.clone()))
    }

    /// The corners of everything, with room for what is written around it.
    pub fn bounds(&self) -> Option<(Position, Position)> {
        let mut all = self.places.values().chain(&self.hubs);
        let first = *all.next()?;
        let (low, high) = all.fold((first, first), |(l, h), p| {
            (at(l.x.min(p.x), l.y.min(p.y)), at(h.x.max(p.x), h.y.max(p.y)))
        });
        Some((at(low.x - 110.0, low.y - 130.0), at(high.x + 110.0, high.y + 100.0)))
    }

    /// Where a dragged node goes, and the lines it is on with others.
    pub fn snap(&self, node: &str, to: Position) -> (Position, Guides) {
        let others = || self.places.iter().filter(|(n, _)| *n != node).map(|(_, p)| *p);
        let nearest = |v: f64, all: &mut dyn Iterator<Item = f64>| {
            all.filter(|o| (o - v).abs() <= ALIGN).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        };
        let x = nearest(to.x, &mut others().map(|p| p.x));
        let y = nearest(to.y, &mut others().map(|p| p.y));
        let tidy = layout::snap(to);
        (at(x.unwrap_or(tidy.x), y.unwrap_or(tidy.y)), Guides { x, y })
    }

    pub fn nudged(&self, node: &str, dx: f64, dy: f64) -> Option<Position> {
        self.places.get(node).map(|p| at(p.x + dx * GRID, p.y + dy * GRID))
    }
}

/// Lines a dragged node shares with another.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Guides {
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// A cable is a line. Anything else has something in the middle.
pub fn is_plain(link: &Link) -> bool {
    link.kind == LinkKind::Cable && !link.external && link.members.len() == 2
}

/// How far a point is from a line between two others.
pub fn from_line(p: Position, a: Position, b: Position) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let long = dx * dx + dy * dy;
    let t = if long == 0.0 { 0.0 } else { (((p.x - a.x) * dx + (p.y - a.y) * dy) / long).clamp(0.0, 1.0) };
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

/// The part of an address its subnet does not say: `.7` in a /24, `::7` in a /64.
pub fn host_part(address: IpNet) -> String {
    match address {
        IpNet::V4(a) => {
            let from = usize::from(a.prefix_len() / 8).min(3);
            a.addr().octets()[from..].iter().map(|o| format!(".{o}")).collect()
        }
        IpNet::V6(a) => {
            let host = u128::from(a.addr()) & u128::from(a.hostmask());
            std::net::Ipv6Addr::from(host).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Scene {
        let app = App::new();
        app.open(include_str!("../../examples/demo.toml")).unwrap();
        Scene::new(&app)
    }

    #[test]
    fn the_pointer_hits_what_is_drawn() {
        let s = demo();
        let pc1 = s.places["pc1"];
        assert_eq!(s.target_at(pc1), Some(Target::Node("pc1".into())));
        assert_eq!(s.port_at(at(pc1.x + PORT.0, pc1.y + PORT.1)), Some("pc1"));
        assert_eq!(s.target_at(s.hubs[0]), Some(Target::Link("pc1-r1".into())));
        assert_eq!(s.target_at(at(pc1.x + 60.0, pc1.y + 5.0)), Some(Target::Link("pc1-r1".into())));
        assert_eq!(s.target_at(at(pc1.x, pc1.y + 300.0)), None);
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer() {
        let size = (800.0, 600.0);
        let mut c = Camera { middle: at(40.0, -7.0), zoom: 0.8 };
        let before = c.world(size, 700.0, 50.0);
        c.zoom_at(size, 700.0, 50.0, 2.0);
        let after = c.world(size, 700.0, 50.0);
        assert!((before.x - after.x).abs() < 1e-9 && (before.y - after.y).abs() < 1e-9);
        let (x, y) = c.screen(size, after);
        assert!((x - 700.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
        c.zoom_at(size, 0.0, 0.0, 1000.0);
        assert_eq!(c.zoom, *Camera::ZOOM.end());
    }

    #[test]
    fn fitting_shows_every_node() {
        let s = demo();
        for size in [(900.0, 600.0), (360.0, 500.0)] {
            let c = Camera::fit(size, s.bounds());
            for p in s.places.values() {
                let (x, y) = c.screen(size, *p);
                assert!(x > 0.0 && x < size.0 && y > 0.0 && y < size.1, "{size:?}: {x}, {y}");
            }
        }
    }

    #[test]
    fn a_dragged_node_lines_up_with_others_and_otherwise_with_the_grid() {
        let s = demo();
        let r1 = s.places["r1"];
        let (p, g) = s.snap("pc2", at(r1.x + 5.0, r1.y + 203.0));
        assert_eq!((p.x, g.x, g.y), (r1.x, Some(r1.x), None));
        assert_eq!(p.y % GRID, 0.0);
    }

    #[test]
    fn only_the_part_the_subnet_leaves_open_is_written() {
        for (address, want) in [
            ("10.0.1.7/24", ".7"),
            ("10.0.1.7/16", ".1.7"),
            ("10.30.12.2/30", ".2"),
            ("10.0.0.1/32", ".1"),
            ("2001:db8:1::7/64", "::7"),
            ("2001:db8::1/127", "::1"),
        ] {
            assert_eq!(host_part(address.parse().unwrap()), want);
        }
    }

    #[test]
    fn a_packet_moves_from_node_to_node_and_one_nobody_got_stays_on_the_cable() {
        use networking_lab_core::{Frame, Traffic};
        let s = demo();
        let mac = [2, 0, 0, 0, 0, 1];
        let bytes = [&[0xff; 6][..], &mac, &[0x12, 0x34]].concat();
        let frame = |node: &str, mac, at| Frame {
            node: node.into(),
            link: "pc1-r1".into(),
            mac,
            sent: None,
            switch: false,
            at,
            length: bytes.len(),
            bytes: bytes.clone(),
        };
        let mut t = Traffic::default();
        t.add(frame("pc1", mac, 1));
        let lost = t.journeys(|_| false)[0].hops[0].clone();
        t.add(frame("r1", [2; 6], 2));
        let got = t.journeys(|_| false)[0].hops[0].clone();
        let (pc1, r1, hub) = (s.places["pc1"], s.places["r1"], s.hubs[0]);
        let x = |hop: &Hop, t: f64| s.flight(hop, t)[0].x;
        assert!(pc1.x < x(&got, 0.0) && x(&got, 0.0) < hub.x);
        assert!((x(&got, 0.5) - hub.x).abs() < 1e-6);
        assert!(hub.x < x(&got, 1.0) && x(&got, 1.0) < r1.x);
        assert!((x(&lost, 1.0) - hub.x).abs() < 1e-6);
    }

    #[test]
    fn a_path_follows_the_cables_and_jumps_only_where_nobody_answered() {
        use networking_lab_core::Family;
        use networking_lab_engine::Hop;
        let app = App::new();
        app.open(include_str!("../../examples/demo.toml")).unwrap();
        let s = Scene::new(&app);
        let hop = |node: Option<&str>, link: Option<&str>| Hop {
            node: node.map(String::from),
            link: link.map(String::from),
            address: None,
            ms: None,
        };
        let path = |hops| Path {
            from: "pc1".into(),
            to: "pc2".into(),
            family: Family::V6,
            address: "2001:db8::1".parse().unwrap(),
            hops,
            reached: true,
            reason: None,
        };
        let (legs, last) =
            s.legs(&path(vec![hop(Some("r1"), Some("pc1-r1")), hop(Some("pc2"), Some("r1-pc2"))]));
        assert_eq!((legs.len(), last.as_str()), (4, "pc2"));
        assert_eq!((legs[0].from, legs[0].to), (s.places["pc1"], s.hubs[0]));
        assert!(legs.windows(2).all(|w| w[0].to == w[1].from) && legs.iter().all(|l| l.known));

        let (legs, _) = s.legs(&path(vec![hop(None, None), hop(Some("pc2"), None)]));
        assert_eq!(legs, [Leg { from: s.places["pc1"], to: s.places["pc2"], known: false }]);
        assert_eq!(s.legs(&path(vec![])), (vec![], "pc1".to_string()));
    }
}

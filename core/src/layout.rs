// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where things are drawn. A topology written by hand says nothing about it, and every shell
//! should still draw it alike.
//!
//! Positions are the middle of a node, in units that are pixels at the usual size. Everything
//! here is a pure function of the topology, so the same file always looks the same.

use std::collections::{HashMap, HashSet, VecDeque};

use indexmap::IndexMap;

use crate::edit::Edit;
use crate::topology::{Kind, LinkKind, Position, Topology};

/// Between neighbours. Wide enough for an IPv6 subnet to be written on the cable.
pub const SPACING: Position = Position { x: 260.0, y: 150.0 };
/// What tidy places are a multiple of.
pub const GRID: f64 = 20.0;
/// No two nodes are placed closer than this unasked.
const CLEARANCE: f64 = 110.0;

fn distance(a: Position, b: Position) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn mean(points: &[Position]) -> Position {
    let n = points.len().max(1) as f64;
    Position {
        x: points.iter().map(|p| p.x).sum::<f64>() / n,
        y: points.iter().map(|p| p.y).sum::<f64>() / n,
    }
}

pub fn snap(p: Position) -> Position {
    // Adding zero turns -0 into 0, which would otherwise end up in the file.
    let round = |v: f64| (v / GRID).round() * GRID + 0.0;
    Position { x: round(p.x), y: round(p.y) }
}

/// A place for every node, in file order: the one the file gives, or else a computed one.
pub fn arrange(t: &Topology) -> IndexMap<String, Position> {
    let auto = columns(t);
    let given = |n: &str| t.layout.get(n).copied();
    let shift = |n: &str| given(n).map(|g| Position { x: g.x - auto[n].x, y: g.y - auto[n].y });
    let shifts: Vec<Position> = t.nodes.keys().filter_map(|n| shift(n)).collect();
    let mut taken: Vec<Position> = t.nodes.keys().filter_map(|n| given(n)).collect();

    let mut places = IndexMap::new();
    for n in t.nodes.keys() {
        let place = given(n).unwrap_or_else(|| {
            if shifts.is_empty() {
                return auto[n.as_str()];
            }
            // Next to a neighbour that has a place, as far as it would be if nothing had one.
            let near = neighbours(t, n).into_iter().find_map(shift).unwrap_or_else(|| mean(&shifts));
            let place = free_spot(
                &taken,
                Position { x: auto[n.as_str()].x + near.x, y: auto[n.as_str()].y + near.y },
            );
            taken.push(place);
            place
        });
        places.insert(n.clone(), place);
    }
    places
}

fn neighbours<'a>(t: &'a Topology, node: &str) -> Vec<&'a str> {
    let on = t.links.iter().filter(|l| l.has(node)).flat_map(|l| &l.members);
    let mut seen = HashSet::new();
    on.map(|m| m.node.as_str())
        .filter(|n| *n != node && t.nodes.contains_key(*n) && seen.insert(*n))
        .collect()
}

/// Steps from the nearest of `from`, for every node that can be reached.
fn steps<'a>(t: &'a Topology, from: &[&'a str]) -> IndexMap<&'a str, usize> {
    let mut found: IndexMap<&str, usize> = from.iter().map(|n| (*n, 0)).collect();
    let mut queue: VecDeque<&str> = from.iter().copied().collect();
    while let Some(n) = queue.pop_front() {
        for next in neighbours(t, n) {
            if !found.contains_key(next) {
                found.insert(next, found[n] + 1);
                queue.push_back(next);
            }
        }
    }
    found
}

/// Left to right along the longest way through the network, which is how people draw one.
fn columns(t: &Topology) -> HashMap<&str, Position> {
    let mut out: HashMap<&str, Position> = HashMap::new();
    let mut alone: Vec<&str> = Vec::new();
    let mut top = 0.0;
    let index = |n: &str| t.nodes.get_index_of(n);
    for n in t.nodes.keys() {
        if out.contains_key(n.as_str()) || alone.contains(&n.as_str()) {
            continue;
        }
        if neighbours(t, n).is_empty() {
            alone.push(n);
            continue;
        }
        // The first of the farthest, so that the order in the file settles ties.
        let farthest = |from: &'_ str| {
            let found = steps(t, &[t.nodes.get_key_value(from).expect("a node").0.as_str()]);
            let most = found.values().copied().max().unwrap_or(0);
            found
                .into_iter()
                .filter(|(_, d)| *d == most)
                .map(|(n, _)| n)
                .min_by_key(|n| index(n))
                .expect("itself")
        };
        let one = farthest(n);
        let other = farthest(one);
        let start = if index(one) <= index(other) { one } else { other };
        // Everything that hangs on the same switch and leads nowhere else starts there too.
        let mut from = vec![start];
        let links: Vec<_> = t.links.iter().filter(|l| l.has(start)).collect();
        if let [link] = links[..] {
            let leads_on = |n: &str| t.links.iter().filter(|l| l.has(n)).count() > 1;
            if link.members.iter().any(|m| leads_on(&m.node)) {
                let others = link.members.iter().map(|m| m.node.as_str());
                from.extend(others.filter(|n| *n != start && index(n).is_some() && !leads_on(n)));
            }
        }

        let found = steps(t, &from);
        let last = found.values().copied().max().unwrap_or(0);
        let mut place: HashMap<&str, Position> = HashMap::new();
        for column in 0..=last {
            let mut here: Vec<&str> = found.iter().filter(|(_, d)| **d == column).map(|(n, _)| *n).collect();
            // Beside what it is connected to, so that cables cross less.
            let height = |n: &str| {
                let before: Vec<Position> =
                    neighbours(t, n).into_iter().filter_map(|m| place.get(m).copied()).collect();
                mean(&before).y
            };
            here.sort_by(|a, b| height(a).total_cmp(&height(b)).then(index(a).cmp(&index(b))));
            let middle = (here.len() - 1) as f64 / 2.0;
            let spots: Vec<_> = here
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    (*n, Position { x: column as f64 * SPACING.x, y: (i as f64 - middle) * SPACING.y })
                })
                .collect();
            place.extend(spots);
        }
        let highest = place.values().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let lowest = place.values().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        for (n, p) in place {
            out.insert(n, Position { x: p.x, y: p.y - highest + top });
        }
        top += lowest - highest + SPACING.y;
    }
    for (i, n) in alone.into_iter().enumerate() {
        out.insert(n, Position { x: i as f64 * SPACING.y, y: top });
    }
    out
}

/// Where the cables of each link meet, in link order: the middle of a cable, or its switch.
pub fn hubs(t: &Topology, places: &IndexMap<String, Position>) -> Vec<Position> {
    let middle = mean(&places.values().copied().collect::<Vec<_>>());
    let ends = |i: usize| -> Vec<Position> {
        t.links[i].members.iter().filter_map(|m| places.get(&m.node).copied()).collect()
    };
    let pair = |i: usize| {
        let l = &t.links[i];
        let mut names: Vec<&str> = l.members.iter().map(|m| m.node.as_str()).collect();
        names.sort_unstable();
        (l.kind == LinkKind::Cable && names.len() == 2).then_some(names)
    };
    (0..t.links.len())
        .map(|i| match &ends(i)[..] {
            [] => middle,
            // Away from everything else.
            [one] => {
                let (dx, dy) = (one.x - middle.x, one.y - middle.y);
                let far = dx.hypot(dy);
                let (dx, dy) = if far < 1.0 { (1.0, 0.0) } else { (dx / far, dy / far) };
                Position { x: one.x + dx * SPACING.y, y: one.y + dy * SPACING.y }
            }
            [a, b] if pair(i).is_some() => {
                // Cables between the same two nodes are drawn side by side.
                let same: Vec<usize> = (0..t.links.len()).filter(|j| pair(*j) == pair(i)).collect();
                let at = same.iter().position(|j| *j == i).unwrap_or(0) as f64;
                let off = (at - (same.len() - 1) as f64 / 2.0) * 70.0;
                let long = distance(*a, *b).max(1.0);
                // Always seen from the same end, whichever way round each cable is written.
                let way = if (a.x, a.y) <= (b.x, b.y) { 1.0 } else { -1.0 };
                let m = mean(&[*a, *b]);
                Position { x: m.x - (b.y - a.y) / long * off * way, y: m.y + (b.x - a.x) / long * off * way }
            }
            ends => {
                // Halfway across, not the average, which many hosts on one side would pull to them.
                let span = |v: fn(&Position) -> f64| {
                    let all = || ends.iter().map(v);
                    (all().fold(f64::INFINITY, f64::min) + all().fold(f64::NEG_INFINITY, f64::max)) / 2.0
                };
                let mut hub = Position { x: span(|p| p.x), y: span(|p| p.y) };
                // A switch between three nodes in a row would sit on the middle one.
                while places.values().any(|p| distance(*p, hub) < 70.0) {
                    hub.y += 30.0;
                }
                hub
            }
        })
        .collect()
}

/// Edits that write down where every node is drawn now, for those the file has no place for.
/// Put them before an edit that changes the drawing, or what was computed shifts under it.
pub fn pin(t: &Topology) -> Vec<Edit> {
    let missing = arrange(t).into_iter().filter(|(n, _)| !t.layout.contains_key(n));
    missing.map(|(node, to)| Edit::Move { node, to }).collect()
}

/// The next name nothing uses: `pc1`, `pc2`, … or `r1`, or `srv1`
pub fn free_name(t: &Topology, kind: Kind) -> String {
    let stem = match kind {
        Kind::Host => "pc",
        Kind::Router => "r",
        Kind::Server => "srv",
        Kind::Switch => "sw",
    };
    (1..).map(|i| format!("{stem}{i}")).find(|n| !t.nodes.contains_key(n)).expect("numbers do not end")
}

/// The nearest tidy place to `near` that keeps clear of what is there.
pub fn free_spot(taken: &[Position], near: Position) -> Position {
    let start = snap(near);
    let free = |p: &Position| taken.iter().all(|t| distance(*t, *p) >= CLEARANCE);
    for ring in 0..200i32 {
        let cells = (-ring..=ring).flat_map(|y| (-ring..=ring).map(move |x| (x, y)));
        let around = cells.filter(|(x, y)| x.abs().max(y.abs()) == ring);
        let spots = around
            .map(|(x, y)| Position { x: start.x + f64::from(x) * GRID, y: start.y + f64::from(y) * GRID });
        // Beside rather than below, when both are as near.
        let nearest = spots
            .filter(free)
            .min_by(|a, b| distance(*a, start).total_cmp(&distance(*b, start)).then(b.x.total_cmp(&a.x)));
        if let Some(spot) = nearest {
            return spot;
        }
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;

    fn read(text: &str) -> Topology {
        text.parse().unwrap()
    }

    fn demo() -> Topology {
        read(include_str!("../../examples/demo.toml"))
    }

    #[test]
    fn a_chain_is_drawn_left_to_right() {
        let p = arrange(&demo());
        assert!(p["pc1"].x < p["r1"].x && p["r1"].x < p["pc2"].x);
        assert!(p.values().all(|q| q.y == p["pc1"].y));
        assert_eq!(p.keys().collect::<Vec<_>>(), ["pc1", "r1", "pc2"]);
    }

    #[test]
    fn hosts_on_one_switch_stand_in_one_column() {
        let p = arrange(&read(include_str!("../../examples/ospf.toml")));
        assert_eq!(p["pc1"].x, p["pc2"].x);
        assert!(p["pc1"].x < p["r1"].x && p["r3"].x < p["srv"].x);
    }

    #[test]
    fn nothing_overlaps_in_any_example() {
        for text in [
            include_str!("../../examples/demo.toml"),
            include_str!("../../examples/ospf.toml"),
            include_str!("../../examples/internet.toml"),
            include_str!("../../examples/old-and-new.toml"),
            include_str!("../../examples/ipv6-core.toml"),
            include_str!("../../examples/ring.toml"),
            // Its own places are left out: it has to be readable without them.
            include_str!("../../examples/company.toml").split("[layout]").next().unwrap(),
            include_str!("../../examples/two-sites.toml"),
            "name='t'\n[nodes]\na={}\nb={}\nc={}\nd={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','c']",
        ] {
            let t = read(text);
            let places = arrange(&t);
            let mut all: Vec<Position> = places.values().copied().collect();
            all.extend(hubs(&t, &places));
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    assert!(distance(*a, *b) >= 60.0, "{a:?} and {b:?} in {}", t.name);
                }
            }
        }
    }

    #[test]
    fn a_place_in_the_file_wins_and_the_rest_follow_it() {
        let mut t = demo();
        t.layout.insert("r1".into(), Position { x: 1000.0, y: 500.0 });
        let p = arrange(&t);
        assert_eq!(p["r1"], Position { x: 1000.0, y: 500.0 });
        assert_eq!(p["pc1"], Position { x: 1000.0 - SPACING.x, y: 500.0 });
    }

    #[test]
    fn after_pinning_moving_one_node_moves_no_other() {
        let app = App::new();
        app.open(include_str!("../../examples/ospf.toml")).unwrap();
        let before = arrange(&app.topology());
        let mut edits = pin(&app.topology());
        assert_eq!(edits.len(), 6);
        edits.push(Edit::Move { node: "r2".into(), to: Position { x: -40.0, y: 900.0 } });
        app.apply_all(&edits).unwrap();
        let after = arrange(&app.topology());
        assert!(before.iter().all(|(n, p)| n == "r2" || after[n] == *p));
        assert!(pin(&app.topology()).is_empty());
        app.undo();
        assert!(app.topology().layout.is_empty(), "one step");
    }

    #[test]
    fn cables_between_the_same_nodes_are_side_by_side() {
        let t = read(
            "name='t'\n[nodes]\na={}\nb={}\n[[links]]\nname='x'\nsubnet='10.0.0.0/24'\nmembers=['a','b']\n\
             [[links]]\nname='y'\nsubnet='10.1.0.0/24'\nmembers=['b','a']",
        );
        let h = hubs(&t, &arrange(&t));
        assert!(distance(h[0], h[1]) > 60.0, "{h:?}");
    }

    #[test]
    fn a_new_node_gets_a_free_name_and_a_free_spot() {
        let t = demo();
        assert_eq!(free_name(&t, Kind::Host), "pc3");
        assert_eq!(free_name(&t, Kind::Router), "r2");
        assert_eq!(free_name(&t, Kind::Server), "srv1");
        let taken: Vec<Position> = arrange(&t).values().copied().collect();
        let spot = free_spot(&taken, taken[0]);
        assert!(taken.iter().all(|p| distance(*p, spot) >= CLEARANCE));
        assert_eq!(free_spot(&[], Position { x: 33.0, y: -7.0 }), Position { x: 40.0, y: 0.0 });
    }
}

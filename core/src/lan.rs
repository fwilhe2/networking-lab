// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Who hears whom without a router: the broadcast domains.
//!
//! Without a switch each link is one of its own. A switch joins those of its links that carry
//! the same VLAN, and a link that carries several is part of several. Subnets belong to these
//! domains and not to cables, so one is written on any link of the domain that has no choice of
//! VLANs, and holds for all of it.

use ipnet::IpNet;

use crate::topology::{Family, Kind, Link, Topology};

/// One VLAN on one link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// An index into the topology's links.
    pub link: usize,
    /// Set where the frames carry a tag.
    pub tag: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lan {
    /// Unique. The name of the link if there is only one.
    pub name: String,
    /// None where there is no switch.
    pub vlan: Option<u16>,
    /// In the order of the links.
    pub places: Vec<Place>,
}

impl Lan {
    pub fn place(&self, link: usize) -> Option<Place> {
        self.places.iter().copied().find(|p| p.link == link)
    }

    /// The links a subnet of this domain can be written on.
    pub fn untagged<'t>(&self, t: &'t Topology) -> impl Iterator<Item = &'t Link> + use<'t, '_> {
        self.places.iter().filter(|p| p.tag.is_none()).map(|p| &t.links[p.link])
    }

    /// The first one written. That there is only one is for the plan to say.
    pub fn subnet(&self, t: &Topology, family: Family) -> Option<IpNet> {
        self.untagged(t).find_map(|l| l.subnet(family))
    }

    /// What to call it in a sentence.
    pub fn title(&self, t: &Topology) -> String {
        match self.vlan {
            None => self.name.clone(),
            Some(v) => format!("VLAN {v} on {}", t.links[self.places[0].link].name),
        }
    }
}

/// The link that the subnet of this one is written on: itself, or another of the same VLAN. None
/// on a trunk without a native VLAN, which has no subnet of its own.
pub fn subnet_written_on(t: &Topology, link: usize) -> Option<usize> {
    let all = lans(t);
    let lan = all.iter().find(|l| l.place(link).is_some_and(|p| p.tag.is_none()))?;
    let written = |l: &usize| !t.links[*l].subnets.is_empty();
    let mut untagged = lan.places.iter().filter(|p| p.tag.is_none()).map(|p| p.link);
    Some(Some(link).filter(written).or_else(|| untagged.find(written)).unwrap_or(link))
}

pub fn is_switch(t: &Topology, node: &str) -> bool {
    t.nodes.get(node).is_some_and(|n| n.kind == Kind::Switch)
}

/// Whether a switch is on a link, so that it has VLANs.
pub fn is_switched(t: &Topology, link: &Link) -> bool {
    link.members.iter().any(|m| is_switch(t, &m.node))
}

/// All of them, in the order of the first link of each.
pub fn lans(t: &Topology) -> Vec<Lan> {
    // Each VLAN of each link, and the number of the domain it is in.
    let mut places: Vec<(Place, Option<u16>, usize)> = Vec::new();
    for (link, l) in t.links.iter().enumerate() {
        let mut add = |tag, vlan| places.push((Place { link, tag }, vlan, places.len()));
        if is_switched(t, l) {
            if let Some(v) = l.untagged() {
                add(None, Some(v));
            }
            l.vlans.iter().for_each(|v| add(Some(*v), Some(*v)));
        } else {
            add(None, None);
        }
    }
    for switch in t.nodes.keys().filter(|n| is_switch(t, n)) {
        for i in 0..places.len() {
            for j in i + 1..places.len() {
                let on = |k: usize| t.links[places[k].0.link].has(switch);
                if places[i].1 == places[j].1 && on(i) && on(j) {
                    let (keep, gone) = (places[i].2.min(places[j].2), places[i].2.max(places[j].2));
                    places.iter_mut().filter(|p| p.2 == gone).for_each(|p| p.2 = keep);
                }
            }
        }
    }
    let mut out = Vec::new();
    for domain in 0..places.len() {
        let mine: Vec<_> = places.iter().filter(|p| p.2 == domain).collect();
        let Some((first, vlan, _)) = mine.first() else { continue };
        let link = &t.links[first.link].name;
        let name = match vlan {
            Some(v) => format!("{link}/{v}"),
            None => link.clone(),
        };
        out.push(Lan { name, vlan: *vlan, places: mine.iter().map(|p| p.0).collect() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(links: &str) -> Vec<String> {
        let nodes = "a={}\nb={}\nc={}\nr={kind='router'}\ns1={kind='switch'}\ns2={kind='switch'}";
        let t: Topology = format!("name='t'\n[nodes]\n{nodes}\n{links}").parse().unwrap();
        let place = |p: &Place| {
            let tag = p.tag.map_or(String::new(), |v| format!(" tag {v}"));
            t.links[p.link].name.clone() + &tag
        };
        let words = |l: &Lan| l.places.iter().map(place).collect::<Vec<_>>().join(", ");
        lans(&t).iter().map(|l| format!("{}: {}", l.name, words(l))).collect()
    }

    #[test]
    fn a_link_without_a_switch_is_a_lan() {
        let found = read("[[links]]\nmembers=['a','r']\n[[links]]\nmembers=['r','b']");
        assert_eq!(found, ["a-r: a-r", "r-b: r-b"]);
    }

    #[test]
    fn a_switch_joins_its_links_and_vlans_part_them() {
        let all =
            "[[links]]\nmembers=['a','s1']\n[[links]]\nmembers=['b','s1']\n[[links]]\nmembers=['c','s1']";
        assert_eq!(read(all), ["a-s1/1: a-s1, b-s1, c-s1"]);
        let parted =
            all.replacen("members", "vlan=10\nmembers", 1).replacen("members=['c", "vlan=10\nmembers=['c", 1);
        assert_eq!(read(&parted), ["a-s1/10: a-s1, c-s1", "b-s1/1: b-s1"]);
    }

    #[test]
    fn a_trunk_is_in_each_of_its_vlans() {
        let found = read(
            "[[links]]\nvlan=10\nmembers=['a','s1']\n[[links]]\nvlan=20\nmembers=['b','s1']\n\
             [[links]]\nvlans=[10,20]\nmembers=['s1','s2']\n[[links]]\nvlans=[10,20]\nvlan=99\nmembers=['s2','r']\n\
             [[links]]\nvlan=20\nmembers=['c','s2']",
        );
        assert_eq!(
            found,
            [
                "a-s1/10: a-s1, s1-s2 tag 10, s2-r tag 10",
                "b-s1/20: b-s1, s1-s2 tag 20, s2-r tag 20, c-s2",
                "s2-r/99: s2-r"
            ]
        );
    }

    #[test]
    fn a_router_does_not_join_what_is_the_same_vlan_twice() {
        let found = read("[[links]]\nmembers=['s1','r']\n[[links]]\nmembers=['r','s2']");
        assert_eq!(found, ["s1-r/1: s1-r", "r-s2/1: r-s2"]);
    }

    #[test]
    fn switches_in_a_ring_are_one_lan() {
        let found = read(
            "[[links]]\nname='x'\nmembers=['s1','s2']\n[[links]]\nname='y'\nmembers=['s1','s2']\n\
             [[links]]\nmembers=['a','s1']",
        );
        assert_eq!(found, ["x/1: x, y, a-s1"]);
    }
}

// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Changing a topology as text, so the comments and layout a person wrote survive.
//!
//! Every edit is checked by reading the result back. One that would leave a file that cannot
//! be opened is refused and changes nothing. One that leaves a network with *problems* is fine:
//! a network is wrong most of the time while it is being drawn.

use std::net::IpAddr;

use ipnet::IpNet;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use crate::lan::{Lan, is_switch, is_switched, lans, subnet_written_on};
use crate::topology::{Dhcp, Family, Kind, Link, ParseError, Position, Route, Routing, Topology, is_name};

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// What already runs keeps its old name, and is another lab from then on.
    RenameLab {
        to: String,
    },
    AddNode {
        node: String,
        kind: Kind,
    },
    /// Also detaches it everywhere; a cable that loses an end goes with it.
    RemoveNode {
        node: String,
    },
    RenameNode {
        node: String,
        to: String,
    },
    SetNode {
        node: String,
        change: NodeChange,
    },
    /// Two nodes make a cable, more make a segment. No subnets means: pick free ones, one per
    /// family, unless a switch joins it to something that has one. The VLANs are as in
    /// [`Link`], and only mean something with a switch.
    Connect {
        nodes: Vec<String>,
        name: Option<String>,
        subnets: Vec<IpNet>,
        external: bool,
        vlan: Option<u16>,
        vlans: Vec<u16>,
    },
    Attach {
        link: String,
        node: String,
        addresses: Vec<IpAddr>,
    },
    Detach {
        link: String,
        node: String,
    },
    RemoveLink {
        link: String,
    },
    SetLink {
        link: String,
        change: LinkChange,
    },
    Move {
        node: String,
        to: Position,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeChange {
    Kind(Kind),
    /// `None` goes back to the default for its kind.
    Image(Option<String>),
    Families(Vec<Family>),
    Routing(Routing),
    /// Empty: find one.
    Gateways(Vec<IpAddr>),
    Routes(Vec<Route>),
    /// `None` removes it, which brings back a generated one.
    File {
        path: String,
        content: Option<String>,
    },
    /// A switch's priority in the spanning tree. `None` leaves it to the switches.
    Priority(Option<u16>),
    Dhcp(Option<Dhcp>),
    /// Commands for when it is up, in order.
    Run(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkChange {
    /// On a link with a switch they are those of its VLAN, wherever that has them written.
    Subnets(Vec<IpNet>),
    External(bool),
    /// Empty: allocate.
    Addresses {
        node: String,
        addresses: Vec<IpAddr>,
    },
    /// The VLAN of frames without a tag, and those with one. The subnet of a VLAN that others
    /// are still in stays with them.
    Vlans {
        vlan: Option<u16>,
        vlans: Vec<u16>,
    },
}

type Result<T = ()> = std::result::Result<T, ParseError>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(ParseError(message.into()))
}

pub fn apply(text: &str, edit: &Edit) -> Result<String> {
    let before: Topology = text.parse()?;
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| ParseError(e.to_string()))?;
    Editor { before: before.clone(), doc: &mut doc }.run(edit)?;
    let after: Topology = doc.to_string().parse()?;
    for (link, subnets) in orphans(&before, &after) {
        Editor { before: after.clone(), doc: &mut doc }
            .link_table(link)?
            .insert("subnet", one_or_many(&subnets));
    }
    Ok(doc.to_string())
}

/// VLANs that lost the link their subnet was written on, and another link to write it on.
fn orphans(before: &Topology, after: &Topology) -> Vec<(usize, Vec<IpNet>)> {
    let had = lans(before);
    let subnets = |t: &Topology, lan: &Lan| -> Vec<IpNet> {
        Family::ALL.iter().filter_map(|f| lan.subnet(t, *f)).collect()
    };
    let mut used: Vec<IpNet> = after.links.iter().flat_map(|l| l.subnets.clone()).collect();
    let mut out = Vec::new();
    for lan in lans(after).iter().filter(|l| l.vlan.is_some() && subnets(after, l).is_empty()) {
        let Some(place) = lan.places.iter().find(|p| p.tag.is_none()) else { continue };
        let same = |old: &&Lan| {
            let mut links = old.untagged(before);
            old.vlan == lan.vlan && links.any(|l| lan.untagged(after).any(|n| n.name == l.name))
        };
        let lost = had.iter().find(same).map(|old| subnets(before, old)).unwrap_or_default();
        if !lost.is_empty() && !lost.iter().any(|s| used.contains(s)) {
            used.extend(&lost);
            out.push((place.link, lost));
        }
    }
    out
}

/// What a link without a subnet of its own needs written on it: nothing where it only carries
/// frames for others, or joins a VLAN that has one.
fn needed_subnets(t: &Topology, link: usize) -> Vec<IpNet> {
    let all = lans(t);
    let Some(lan) = all.iter().find(|l| l.place(link).is_some_and(|p| p.tag.is_none())) else {
        return Vec::new();
    };
    let ends = lan.places.iter().flat_map(|p| &t.links[p.link].members).any(|m| !is_switch(t, &m.node));
    let has = Family::ALL.iter().any(|f| lan.subnet(t, *f).is_some());
    if lan.vlan.is_some() && (has || !ends) { Vec::new() } else { free_subnets(t) }
}

/// The name a new link has if none is given, and one that is free if that is taken.
fn free_link_name(t: &Topology, nodes: &[String]) -> Option<String> {
    let usual = match nodes {
        [a, b] => format!("{a}-{b}"),
        _ => format!("lan{}", t.links.len() + 1),
    };
    let taken = |name: &str| t.links.iter().any(|l| l.name == name);
    taken(&usual)
        .then(|| (2..).map(|i| format!("{usual}-{i}")).find(|n| !taken(n)).expect("numbers do not end"))
}

struct Editor<'a> {
    /// What the text said before the edit. Links are in the same order as in `doc`.
    before: Topology,
    doc: &'a mut DocumentMut,
}

impl Editor<'_> {
    fn run(&mut self, edit: &Edit) -> Result {
        match edit {
            Edit::RenameLab { to } => {
                let name = self.doc.get_mut("name").and_then(Item::as_value_mut);
                let name = name.expect("a topology without a name does not open");
                let decor = name.decor().clone();
                *name = to.as_str().into();
                *name.decor_mut() = decor;
            }
            Edit::AddNode { node, kind } => {
                self.vacant(node)?;
                let mut spec = InlineTable::new();
                spec.insert("kind", kind.id().into());
                self.table("nodes")?.insert(node, Item::Value(spec.into()));
            }
            Edit::RemoveNode { node } => self.remove_node(node)?,
            Edit::RenameNode { node, to } => self.rename_node(node, to)?,
            Edit::SetNode { node, change } => {
                self.known(node)?;
                let nodes = self.table("nodes")?;
                let Some(item) = nodes.get_mut(node) else {
                    return fail(format!("no node called {node}"));
                };
                let Some(spec) = item.as_table_like_mut() else {
                    return fail(format!("node {node} is not written as a table"));
                };
                set_node(spec, change);
                // The last entry had the space before the brace, and is not the last any more.
                if let Some(inline) = item.as_inline_table_mut() {
                    inline.fmt();
                }
            }
            Edit::Connect { nodes, name, subnets, external, vlan, vlans } => {
                for n in nodes {
                    self.known(n)?;
                }
                if nodes.len() + usize::from(*external) < 2 {
                    return fail("connect at least two nodes, or one to the outside");
                }
                if let Some(n) = name
                    && !is_name(n)
                {
                    return fail(format!("link name \"{n}\": use lowercase letters, digits and '-'"));
                }
                let name = name.clone().or_else(|| free_link_name(&self.before, nodes));
                let subnets = if subnets.is_empty() {
                    let mut then = self.before.clone();
                    then.links.push(Link {
                        name: name.clone().unwrap_or_default(),
                        kind: crate::LinkKind::Cable,
                        subnets: Vec::new(),
                        external: *external,
                        members: nodes
                            .iter()
                            .map(|n| crate::Member { node: n.clone(), addresses: Vec::new() })
                            .collect(),
                        vlan: *vlan,
                        vlans: vlans.clone(),
                    });
                    needed_subnets(&then, self.before.links.len())
                } else {
                    subnets.clone()
                };
                let mut link = Table::new();
                if !self.before.links.is_empty() || !self.before.nodes.is_empty() {
                    link.decor_mut().set_prefix("\n");
                }
                if let Some(n) = &name {
                    link.insert("name", string(n));
                }
                put_vlans(&mut link, *vlan, vlans);
                if !subnets.is_empty() {
                    link.insert("subnet", one_or_many(&subnets));
                }
                if *external {
                    link.insert("external", toml_edit::value(true));
                }
                link.insert("members", toml_edit::value(nodes.iter().collect::<Array>()));
                self.links()?.push(link);
            }
            Edit::Attach { link, node, addresses } => {
                self.known(node)?;
                let i = self.link(link)?;
                if self.before.links[i].has(node) {
                    return fail(format!("{node} is already on {link}"));
                }
                let mut l = self.before.links[i].clone();
                l.members.push(crate::Member { node: node.clone(), addresses: addresses.clone() });
                self.write_members(i, &l)?;
            }
            Edit::Detach { link, node } => {
                let i = self.link(link)?;
                if !self.before.links[i].has(node) {
                    return fail(format!("{node} is not on {link}"));
                }
                let mut l = self.before.links[i].clone();
                l.members.retain(|m| m.node != *node);
                self.write_members(i, &l)?;
            }
            Edit::RemoveLink { link } => {
                let i = self.link(link)?;
                self.links()?.remove(i);
            }
            Edit::SetLink { link, change } => {
                let i = self.link(link)?;
                match change {
                    LinkChange::Subnets(subnets) => {
                        let on = subnet_written_on(&self.before, i).unwrap_or(i);
                        self.link_table(on)?.insert("subnet", one_or_many(subnets));
                    }
                    LinkChange::External(true) => {
                        self.link_table(i)?.insert("external", toml_edit::value(true));
                    }
                    LinkChange::External(false) => {
                        self.link_table(i)?.remove("external");
                    }
                    LinkChange::Vlans { vlan, vlans } => {
                        let alone = lans(&self.before)
                            .iter()
                            .find(|l| l.place(i).is_some_and(|p| p.tag.is_none()))
                            .is_none_or(|l| l.untagged(&self.before).count() == 1);
                        let mut then = self.before.clone();
                        then.links[i].vlan = *vlan;
                        then.links[i].vlans = vlans.clone();
                        then.links[i].subnets.clear();
                        let switched = is_switched(&then, &then.links[i]);
                        let needed = needed_subnets(&then, i);
                        let table = self.link_table(i)?;
                        table.remove("vlan");
                        table.remove("vlans");
                        put_vlans(table, *vlan, vlans);
                        if switched && needed.is_empty() {
                            table.remove("subnet");
                        } else if switched && !alone {
                            table.insert("subnet", one_or_many(&needed));
                        }
                    }
                    LinkChange::Addresses { node, addresses } => {
                        let mut l = self.before.links[i].clone();
                        let Some(m) = l.members.iter_mut().find(|m| m.node == *node) else {
                            return fail(format!("{node} is not on {link}"));
                        };
                        m.addresses = addresses.clone();
                        self.link_table(i)?.insert("members", members_item(&l));
                    }
                }
            }
            Edit::Move { node, to } => {
                self.known(node)?;
                let mut at = InlineTable::new();
                at.insert("x", to.x.into());
                at.insert("y", to.y.into());
                self.table("layout")?.insert(node, Item::Value(at.into()));
            }
        }
        Ok(())
    }

    fn known(&self, node: &str) -> Result {
        if self.before.nodes.contains_key(node) { Ok(()) } else { fail(format!("no node called {node}")) }
    }

    fn vacant(&self, node: &str) -> Result {
        if !is_name(node) {
            return fail(format!("node name \"{node}\": use lowercase letters, digits and '-'"));
        }
        if self.before.nodes.contains_key(node) {
            return fail(format!("there is already a node called {node}"));
        }
        Ok(())
    }

    fn link(&self, name: &str) -> Result<usize> {
        match self.before.links.iter().position(|l| l.name == name) {
            Some(i) => Ok(i),
            None => fail(format!("no link called {name}")),
        }
    }

    fn table(&mut self, key: &str) -> Result<&mut Table> {
        match self.doc.entry(key).or_insert(Item::Table(Table::new())).as_table_mut() {
            Some(t) => Ok(t),
            None => fail(format!("write {key} as a [{key}] table to edit it")),
        }
    }

    fn links(&mut self) -> Result<&mut ArrayOfTables> {
        let item = self.doc.entry("links").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
        match item.as_array_of_tables_mut() {
            Some(l) => Ok(l),
            None => fail("write each link as a [[links]] table to edit it"),
        }
    }

    fn link_table(&mut self, i: usize) -> Result<&mut Table> {
        Ok(self.links()?.get_mut(i).expect("links are in the same order in both"))
    }

    /// Name and kind can both be implied by the members, so changing those pins what they were.
    fn write_members(&mut self, i: usize, link: &Link) -> Result {
        let was = self.before.links[i].kind;
        let table = self.link_table(i)?;
        table.insert("name", string(&link.name));
        match (was, link.members.len()) {
            (crate::LinkKind::Segment, 2) => {
                table.insert("kind", string("segment"));
            }
            (_, 2) => {}
            _ => {
                table.remove("kind");
            }
        }
        table.insert("members", members_item(link));
        Ok(())
    }

    fn remove_node(&mut self, node: &str) -> Result {
        self.known(node)?;
        self.table("nodes")?.remove(node);
        if let Some(layout) = self.doc.get_mut("layout").and_then(Item::as_table_like_mut) {
            layout.remove(node);
        }
        // Backwards, so that removing one does not shift those still to come.
        for i in (0..self.before.links.len()).rev() {
            let mut link = self.before.links[i].clone();
            if !link.has(node) {
                continue;
            }
            link.members.retain(|m| m.node != node);
            if link.kind == crate::LinkKind::Cable || link.members.is_empty() {
                self.links()?.remove(i);
            } else {
                self.write_members(i, &link)?;
            }
        }
        Ok(())
    }

    fn rename_node(&mut self, node: &str, to: &str) -> Result {
        self.known(node)?;
        self.vacant(to)?;
        rename_key(self.table("nodes")?, node, to);
        if self.before.layout.contains_key(node) {
            rename_key(self.table("layout")?, node, to);
        }
        for i in 0..self.before.links.len() {
            let mut link = self.before.links[i].clone();
            if let Some(m) = link.members.iter_mut().find(|m| m.node == node) {
                m.node = to.to_string();
                self.link_table(i)?.insert("members", members_item(&link));
            }
        }
        Ok(())
    }
}

/// Every entry is taken out and put back, because the order of nodes means something: it
/// decides addresses.
fn rename_key(table: &mut Table, from: &str, to: &str) {
    let keys: Vec<String> = table.iter().map(|(k, _)| k.to_string()).collect();
    for k in keys {
        let (key, item) = table.remove_entry(&k).expect("just listed");
        let key =
            if k == from { toml_edit::Key::new(to).with_leaf_decor(key.leaf_decor().clone()) } else { key };
        table.insert_formatted(&key, item);
    }
}

fn set_node(spec: &mut dyn TableLike, change: &NodeChange) {
    let mut put = |key: &str, item: Option<Item>| {
        match item {
            Some(item) => spec.insert(key, item),
            None => spec.remove(key),
        };
    };
    match change {
        NodeChange::Kind(k) => put("kind", Some(string(k.id()))),
        NodeChange::Image(image) => put("image", image.as_deref().map(string)),
        NodeChange::Routing(Routing::Static) => put("routing", None),
        NodeChange::Routing(Routing::Ospf) => put("routing", Some(string("ospf"))),
        NodeChange::Families(f) => {
            let one = match f[..] {
                [Family::V4] => Some("ipv4"),
                [Family::V6] => Some("ipv6"),
                _ => None,
            };
            put("ip", one.map(string));
        }
        NodeChange::Gateways(g) => put("gateway", (!g.is_empty()).then(|| one_or_many(g))),
        NodeChange::Routes(r) => {
            let list: Array = r.iter().map(|r| r.to_string()).collect();
            put("routes", (!r.is_empty()).then(|| toml_edit::value(list)));
        }
        NodeChange::Priority(p) => put("priority", p.map(|p| toml_edit::value(i64::from(p)))),
        NodeChange::Dhcp(d) => put(
            "dhcp",
            d.map(|d| {
                string(match d {
                    Dhcp::Client => "client",
                    Dhcp::Server => "server",
                })
            }),
        ),
        NodeChange::Run(all) => put("run", (!all.is_empty()).then(|| one_or_many(all))),
        NodeChange::File { path, content } => {
            let mut empty = false;
            if let Some(files) = spec.get_mut("files").and_then(Item::as_table_like_mut) {
                match content {
                    Some(c) => files.insert(path, string(c)),
                    None => files.remove(path),
                };
                empty = files.is_empty();
            } else if let Some(c) = content {
                let mut files = InlineTable::new();
                files.insert(path, c.as_str().into());
                spec.insert("files", Item::Value(files.into()));
            }
            if empty {
                spec.remove("files");
            }
        }
    }
}

fn put_vlans(link: &mut Table, vlan: Option<u16>, vlans: &[u16]) {
    if let Some(v) = vlan {
        link.insert("vlan", toml_edit::value(i64::from(v)));
    }
    if !vlans.is_empty() {
        link.insert("vlans", toml_edit::value(vlans.iter().map(|v| i64::from(*v)).collect::<Array>()));
    }
}

fn string(text: &str) -> Item {
    toml_edit::value(text)
}

/// One value stands alone, several make a list.
fn one_or_many<T: ToString>(values: &[T]) -> Item {
    match values {
        [one] => string(&one.to_string()),
        many => toml_edit::value(many.iter().map(|v| v.to_string()).collect::<Array>()),
    }
}

fn members_item(link: &Link) -> Item {
    if link.members.iter().all(|m| m.addresses.is_empty()) {
        return toml_edit::value(link.members.iter().map(|m| &m.node).collect::<Array>());
    }
    let mut table = InlineTable::new();
    for m in &link.members {
        let value = if m.addresses.is_empty() {
            Value::from("auto")
        } else {
            one_or_many(&m.addresses).into_value().expect("built as a value")
        };
        table.insert(&m.node, value);
    }
    toml_edit::value(table)
}

/// The first free pair, 10.0.N.0/24 and 2001:db8:N::/64, with the same digits in both so that
/// one can be read off the other.
///
/// 2001:db8::/32 is reserved for documentation and behaves like public IPv6. Private IPv6
/// (fd00::/8) looks like the obvious choice for a lab, but RFC 6724 ranks it below IPv4 and
/// systems differ in whether they follow, so which version a dual-stack host uses would depend
/// on its image.
fn free_subnets(t: &Topology) -> Vec<IpNet> {
    (1..=254)
        .map(|n| {
            [format!("10.0.{n}.0/24"), format!("2001:db8:{n}::/64")]
                .map(|s| s.parse::<IpNet>().expect("digits only"))
        })
        .find(|pair| {
            let used = t.links.iter().flat_map(|l| &l.subnets);
            !used.into_iter().any(|u| pair.iter().any(|p| p.contains(u) || u.contains(p)))
        })
        .map(Vec::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = include_str!("../../examples/demo.toml");

    fn run(text: &str, edits: &[Edit]) -> (String, Topology) {
        let text = edits.iter().fold(text.to_string(), |t, e| apply(&t, e).unwrap());
        let topology = text.parse().unwrap();
        (text, topology)
    }

    fn s(x: &str) -> String {
        x.to_string()
    }

    fn connect(nodes: &[&str]) -> Edit {
        Edit::Connect {
            nodes: nodes.iter().map(|n| s(n)).collect(),
            name: None,
            subnets: vec![],
            external: false,
            vlan: None,
            vlans: vec![],
        }
    }

    const VLANS: &str = include_str!("../../examples/vlans.toml");

    fn good(t: &Topology) {
        let p = crate::plan(t);
        assert!(p.is_ok(), "{:?}", p.diagnostics);
    }

    #[test]
    fn a_switch_joins_what_is_connected_to_it_to_one_subnet() {
        let add = |n: &str, kind| Edit::AddNode { node: s(n), kind };
        let (text, t) = run(
            "name = \"new\"\n",
            &[
                add("a", Kind::Host),
                add("b", Kind::Host),
                add("sw1", Kind::Switch),
                add("sw2", Kind::Switch),
                connect(&["sw1", "sw2"]),
                connect(&["sw1", "sw2"]),
                connect(&["a", "sw1"]),
                connect(&["b", "sw2"]),
            ],
        );
        let links: Vec<_> = t.links.iter().map(|l| (l.name.as_str(), l.subnets.len())).collect();
        assert_eq!(links, [("sw1-sw2", 0), ("sw1-sw2-2", 0), ("a-sw1", 2), ("b-sw2", 0)], "{text}");
        good(&t);
    }

    #[test]
    fn a_new_cable_can_be_in_a_vlan_or_carry_several() {
        let vlan = |node: &str, vlan, vlans| Edit::Connect {
            nodes: vec![s(node), s("sw2")],
            name: None,
            subnets: vec![],
            external: false,
            vlan,
            vlans,
        };
        let add = |n: &str| Edit::AddNode { node: s(n), kind: Kind::Host };
        let (text, t) =
            run(VLANS, &[add("x"), add("y"), vlan("x", Some(30), vec![]), vlan("y", None, vec![10, 20])]);
        assert!(text.contains("\n[[links]]\nvlan = 30\nsubnet = [\"10.0.1.0/24\""), "{text}");
        assert!(text.contains("\n[[links]]\nvlans = [10, 20]\nmembers = [\"y\", \"sw2\"]"), "{text}");
        good(&t);
    }

    #[test]
    fn a_vlan_keeps_its_subnet_when_the_cable_it_was_written_on_goes() {
        for edit in [
            Edit::RemoveNode { node: s("staff1") },
            Edit::RemoveLink { link: s("sw1-staff1") },
            Edit::SetLink {
                link: s("sw1-staff1"),
                change: LinkChange::Vlans { vlan: Some(20), vlans: vec![] },
            },
        ] {
            let (text, t) = run(VLANS, std::slice::from_ref(&edit));
            let other = t.links.iter().find(|l| l.name == "sw2-staff2").unwrap();
            assert_eq!(other.subnets.len(), 2, "{edit:?}\n{text}");
            good(&t);
        }
    }

    #[test]
    fn a_cable_in_a_new_vlan_gets_a_new_subnet_and_one_alone_keeps_its_own() {
        let set = |link: &str, vlan| Edit::SetLink {
            link: s(link),
            change: LinkChange::Vlans { vlan: Some(vlan), vlans: vec![] },
        };
        let (_, t) = run(VLANS, &[set("sw1-staff1", 30)]);
        assert_eq!(t.links[3].subnets[0].to_string(), "10.0.1.0/24");
        good(&t);
        let (_, t) = run(VLANS, &[set("sw1-staff1", 30), set("sw1-staff1", 31)]);
        assert_eq!(t.links[3].subnets[0].to_string(), "10.0.1.0/24");
        good(&t);
    }

    #[test]
    fn a_subnet_is_changed_where_its_vlan_has_it_written() {
        let subnets = vec!["10.7.0.0/24".parse().unwrap()];
        let (_, t) =
            run(VLANS, &[Edit::SetLink { link: s("sw2-staff2"), change: LinkChange::Subnets(subnets) }]);
        let of = |name: &str| t.links.iter().find(|l| l.name == name).unwrap().subnets.len();
        assert_eq!((of("sw1-staff1"), of("sw2-staff2")), (1, 0));
        good(&t);
    }

    #[test]
    fn a_priority_can_be_set_and_taken_back() {
        let set = |p| Edit::SetNode { node: s("sw2"), change: NodeChange::Priority(p) };
        let (text, t) = run(VLANS, &[set(Some(8192))]);
        assert_eq!(t.nodes["sw2"].priority, Some(8192), "{text}");
        assert_eq!(run(&text, &[set(None)]).0, VLANS);
    }

    fn members(l: &Link) -> Vec<&str> {
        l.members.iter().map(|m| m.node.as_str()).collect()
    }

    #[test]
    fn an_edit_touches_only_its_own_lines() {
        let (text, _) = run(DEMO, &[Edit::AddNode { node: s("pc3"), kind: Kind::Host }]);
        let added: Vec<_> = text.lines().filter(|l| !DEMO.lines().any(|d| d == *l)).collect();
        assert_eq!(added, ["pc3 = { kind = \"host\" }"]);
        assert_eq!(text.lines().count(), DEMO.lines().count() + 1);
    }

    #[test]
    fn a_lab_can_be_drawn_from_nothing() {
        let (text, t) = run(
            "name = \"new\"\n",
            &[
                Edit::AddNode { node: s("a"), kind: Kind::Host },
                Edit::AddNode { node: s("r"), kind: Kind::Router },
                connect(&["a", "r"]),
            ],
        );
        assert_eq!(t.links[0].name, "a-r");
        assert_eq!(
            t.links[0].subnets,
            ["10.0.1.0/24".parse().unwrap(), "2001:db8:1::/64".parse::<IpNet>().unwrap()]
        );
        assert!(crate::plan(&t).is_ok(), "{text}");
    }

    #[test]
    fn picked_subnets_are_free_and_match_across_families() {
        let (_, t) = run(DEMO, &[connect(&["pc1", "pc2"])]);
        assert_eq!(t.links[2].subnets[0].to_string(), "10.0.3.0/24");
        assert_eq!(t.links[2].subnets[1].to_string(), "2001:db8:3::/64");
    }

    #[test]
    fn removing_a_node_takes_its_cables_but_only_leaves_a_segment() {
        let (_, t) = run(
            DEMO,
            &[
                Edit::AddNode { node: s("x"), kind: Kind::Host },
                Edit::Connect {
                    nodes: vec![s("pc1"), s("r1"), s("x")],
                    name: Some(s("lan")),
                    subnets: vec![],
                    external: false,
                    vlan: None,
                    vlans: vec![],
                },
                Edit::Move { node: s("r1"), to: Position { x: 1.0, y: 2.0 } },
                Edit::RemoveNode { node: s("r1") },
            ],
        );
        assert_eq!(t.links.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["lan"]);
        assert_eq!(members(&t.links[0]), ["pc1", "x"]);
        assert!(t.layout.is_empty() && !t.nodes.contains_key("r1"));
    }

    #[test]
    fn renaming_keeps_order_comments_and_connections() {
        let (text, t) = run(DEMO, &[Edit::RenameNode { node: s("pc1"), to: s("laptop") }]);
        assert_eq!(t.nodes.keys().collect::<Vec<_>>(), ["laptop", "r1", "pc2"]);
        assert_eq!(members(&t.links[0]), ["laptop", "r1"]);
        assert!(text.contains("# Two hosts with a router"));
    }

    #[test]
    fn a_lab_gets_another_name_and_keeps_the_rest() {
        let text = DEMO.replace("name = \"demo\"", "name = \"demo\"  # for the course");
        let (after, t) = run(&text, &[Edit::RenameLab { to: s("course") }]);
        assert_eq!(t.name, "course");
        assert_eq!(after, text.replace("\"demo\"", "\"course\""));
        assert!(apply(DEMO, &Edit::RenameLab { to: s("No Spaces") }).is_err());
    }

    #[test]
    fn attach_keeps_the_links_name_and_detach_undoes_it() {
        let attach =
            Edit::Attach { link: s("pc1-r1"), node: s("pc2"), addresses: vec!["10.0.1.9".parse().unwrap()] };
        let (_, t) = run(DEMO, std::slice::from_ref(&attach));
        assert_eq!((t.links[0].name.as_str(), members(&t.links[0])), ("pc1-r1", vec!["pc1", "r1", "pc2"]));
        assert_eq!(t.links[0].members[2].addresses.len(), 1);
        let (_, t) = run(DEMO, &[attach, Edit::Detach { link: s("pc1-r1"), node: s("pc2") }]);
        assert_eq!(members(&t.links[0]), ["pc1", "r1"]);
    }

    #[test]
    fn every_node_property_can_be_set_and_taken_back() {
        let set = |change| Edit::SetNode { node: s("r1"), change };
        let (_, t) = run(
            DEMO,
            &[
                set(NodeChange::Routing(Routing::Ospf)),
                set(NodeChange::Dhcp(Some(Dhcp::Server))),
                set(NodeChange::Run(vec![s("true"), s("echo 'a \"b\"'")])),
                set(NodeChange::Image(Some(s("x:1")))),
                set(NodeChange::Families(vec![Family::V6])),
                set(NodeChange::Gateways(vec!["10.0.1.2".parse().unwrap()])),
                set(NodeChange::Routes(vec!["10.7.0.0/16 via 10.0.2.2".parse().unwrap()])),
                set(NodeChange::File { path: s("/etc/motd"), content: Some(s("one\ntwo\n")) }),
            ],
        );
        let r = &t.nodes["r1"];
        assert_eq!((r.dhcp, &r.run[1][..]), (Some(Dhcp::Server), "echo 'a \"b\"'"));
        assert_eq!(
            (r.routing, r.image.as_deref(), &r.families[..]),
            (Routing::Ospf, Some("x:1"), &[Family::V6][..])
        );
        assert_eq!((r.gateways.len(), r.routes.len(), r.files["/etc/motd"].as_str()), (1, 1, "one\ntwo\n"));
        let (_, t) = run(
            DEMO,
            &[
                set(NodeChange::Image(Some(s("x:1")))),
                set(NodeChange::Image(None)),
                set(NodeChange::Dhcp(Some(Dhcp::Server))),
                set(NodeChange::Dhcp(None)),
                set(NodeChange::Run(vec![s("true"), s("echo 'a \"b\"'")])),
                set(NodeChange::Run(vec![])),
                set(NodeChange::File { path: s("/etc/motd"), content: Some(s("x")) }),
                set(NodeChange::File { path: s("/etc/motd"), content: None }),
                set(NodeChange::Families(vec![Family::V4])),
                set(NodeChange::Families(Family::ALL.to_vec())),
            ],
        );
        assert_eq!(t, DEMO.parse().unwrap());
    }

    #[test]
    fn a_changed_node_is_written_as_a_person_would() {
        let set = |change| Edit::SetNode { node: s("pc1"), change };
        let (text, _) = run(DEMO, &[set(NodeChange::Families(vec![Family::V6]))]);
        assert!(text.contains("\npc1 = { kind = \"host\", ip = \"ipv6\" }\n"), "{text}");
        let (text, _) = run(&text, &[set(NodeChange::Families(Family::ALL.to_vec()))]);
        assert_eq!(text, DEMO);
    }

    #[test]
    fn link_properties_can_be_set() {
        let set = |change| Edit::SetLink { link: s("pc1-r1"), change };
        let (_, t) = run(
            DEMO,
            &[
                set(LinkChange::Subnets(vec!["2001:db8:9::/64".parse().unwrap()])),
                set(LinkChange::External(true)),
                set(LinkChange::Addresses {
                    node: s("pc1"),
                    addresses: vec!["2001:db8:9::5".parse().unwrap()],
                }),
            ],
        );
        let l = &t.links[0];
        assert_eq!((l.subnets.len(), l.external, l.members[0].addresses.len()), (1, true, 1));
        assert_eq!(members(l), ["pc1", "r1"]);
    }

    #[test]
    fn impossible_edits_say_why() {
        let cases = [
            (Edit::AddNode { node: s("pc1"), kind: Kind::Host }, "already"),
            (Edit::AddNode { node: s("Bad One"), kind: Kind::Host }, "lowercase"),
            (Edit::RemoveNode { node: s("nope") }, "no node called nope"),
            (Edit::RenameNode { node: s("pc1"), to: s("pc2") }, "already"),
            (Edit::RemoveLink { link: s("nope") }, "no link called nope"),
            (connect(&["pc1", "nope"]), "no node called nope"),
            (connect(&["pc1"]), "at least two"),
            (Edit::Attach { link: s("pc1-r1"), node: s("pc1"), addresses: vec![] }, "already"),
            (Edit::Detach { link: s("pc1-r1"), node: s("pc2") }, "not on"),
        ];
        for (edit, want) in cases {
            let got = apply(DEMO, &edit).unwrap_err().to_string();
            assert!(got.contains(want), "{edit:?}: {got}");
        }
    }
}

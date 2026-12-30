// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Topology in, plan out: every address and route settled, still nothing about an engine.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use indexmap::IndexMap;
use ipnet::IpNet;
use serde::Serialize;

use crate::topology::{Family, Kind, Link, LinkKind, Routing, Topology, is_name};
use crate::{caddy, frr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Blocks the plan.
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>) -> Diagnostic {
        Diagnostic { level: Level::Error, message: message.into() }
    }
    pub fn warning(message: impl Into<String>) -> Diagnostic {
        Diagnostic { level: Level::Warning, message: message.into() }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let level = if self.level == Level::Error { "error" } else { "warning" };
        write!(f, "{level}: {}", self.message)
    }
}

/// Where a planned route points.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Address(IpAddr),
    /// Out of the lab through this external link. Only the engine knows the next hop's address.
    Outside(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanRoute {
    pub dest: IpNet,
    pub via: Via,
}

impl PlanRoute {
    pub fn family(&self) -> Family {
        Family::of_net(self.dest)
    }
}

impl fmt::Display for PlanRoute {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.via {
            Via::Address(via) => write!(f, "{}", crate::Route { dest: self.dest, via: *via }),
            Via::Outside(link) => write!(f, "{} default via the outside of {link}", self.family()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanInterface {
    /// `eth0`, `eth1`, … in the order the links are written.
    pub name: String,
    pub link: String,
    /// At most one per family, IPv4 first.
    pub addresses: Vec<IpNet>,
}

impl PlanInterface {
    pub fn address(&self, family: Family) -> Option<IpNet> {
        self.addresses.iter().copied().find(|a| Family::of_net(*a) == family)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanNode {
    pub name: String,
    pub kind: Kind,
    pub image: String,
    pub interfaces: Vec<PlanInterface>,
    pub routes: Vec<PlanRoute>,
    /// Interfaces whose outgoing traffic hides behind the node's own address.
    pub masquerade: Vec<String>,
    /// Files by absolute path.
    pub files: IndexMap<String, String>,
}

impl PlanNode {
    pub fn interface_on(&self, link: &str) -> Option<&PlanInterface> {
        self.interfaces.iter().find(|i| i.link == link)
    }

    /// The first address of a family, which is where others reach this node.
    pub fn address(&self, family: Family) -> Option<IpAddr> {
        self.interfaces.iter().find_map(|i| i.address(family)).map(|n| n.addr())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanNetwork {
    pub name: String,
    pub kind: LinkKind,
    pub subnets: Vec<IpNet>,
    pub external: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub lab: String,
    pub networks: Vec<PlanNetwork>,
    pub nodes: Vec<PlanNode>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Plan {
    /// A plan with errors is empty apart from its diagnostics.
    pub fn is_ok(&self) -> bool {
        self.diagnostics.iter().all(|d| d.level != Level::Error)
    }

    pub fn node(&self, name: &str) -> Option<&PlanNode> {
        self.nodes.iter().find(|n| n.name == name)
    }

    /// What a node calls the others, for its `/etc/hosts`. Of a node with several addresses it
    /// gets those on a link both are on, or else the first of each kind.
    pub fn names(&self, node: &str) -> Vec<(&str, IpAddr)> {
        let Some(me) = self.node(node) else { return Vec::new() };
        let mut out = Vec::new();
        for other in self.nodes.iter().filter(|n| n.name != node) {
            for family in Family::ALL {
                let shared = other.interfaces.iter().filter(|i| me.interface_on(&i.link).is_some());
                let near = shared.filter_map(|i| i.address(family)).map(|a| a.addr()).next();
                out.extend(near.or(other.address(family)).map(|a| (other.name.as_str(), a)));
            }
        }
        out
    }
}

/// The project's own image for a kind. Images are data: a topology overrides them per kind and
/// per node. All are Debian stable, and published by `.github/workflows/images.yml`.
pub fn default_image(kind: Kind) -> &'static str {
    match kind {
        Kind::Host => "ghcr.io/fwilhe2/networking-lab-base:trixie",
        Kind::Router => "ghcr.io/fwilhe2/networking-lab-router:trixie",
        Kind::Server => "ghcr.io/fwilhe2/networking-lab-server:trixie",
    }
}

/// The addresses a node may have in a subnet, lowest first and as integers.
///
/// IPv4 loses the network and broadcast addresses. IPv6 has no broadcast, but the all-zeros
/// address belongs to every router on the link (RFC 4291). Point-to-point subnets, /31 and
/// /127, use both of theirs (RFC 3021, RFC 6164).
fn usable(net: IpNet) -> std::ops::RangeInclusive<u128> {
    let first = to_int(net.network());
    let last = to_int(net.broadcast());
    match net {
        _ if net.max_prefix_len() - net.prefix_len() <= 1 => first..=last,
        IpNet::V4(_) => first + 1..=last - 1,
        IpNet::V6(_) => first + 1..=last,
    }
}

fn to_int(addr: IpAddr) -> u128 {
    match addr {
        IpAddr::V4(a) => u32::from(a).into(),
        IpAddr::V6(a) => a.into(),
    }
}

fn to_addr(family: Family, n: u128) -> IpAddr {
    match family {
        Family::V4 => IpAddr::V4(Ipv4Addr::from(n as u32)),
        Family::V6 => IpAddr::V6(Ipv6Addr::from(n)),
    }
}

/// Settles every address and route, and says what is wrong or odd.
pub fn plan(topology: &Topology) -> Plan {
    let mut plan = Plan {
        lab: topology.name.clone(),
        networks: Vec::new(),
        nodes: Vec::new(),
        diagnostics: validate(topology),
    };
    if !plan.is_ok() {
        return plan;
    }
    let addresses = allocate(topology, &mut plan.diagnostics);
    let nodes = topology
        .nodes
        .keys()
        .map(|name| plan_node(topology, name, &addresses, &mut plan.diagnostics))
        .collect();
    if plan.is_ok() {
        plan.nodes = nodes;
        plan.networks = topology
            .links
            .iter()
            .map(|l| PlanNetwork {
                name: l.name.clone(),
                kind: l.kind,
                subnets: Family::ALL.iter().filter_map(|f| l.subnet(*f)).collect(),
                external: l.external,
            })
            .collect();
    }
    plan
}

fn validate(t: &Topology) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut err = |m: String| out.push(Diagnostic::error(m));

    for (name, node) in &t.nodes {
        if !is_name(name) {
            err(format!("node name \"{name}\": use lowercase letters, digits and '-'"));
        }
        if node.routing == Routing::Ospf && node.kind != Kind::Router {
            err(format!("{name}: only a router can run OSPF"));
        }
        for path in node.files.keys().filter(|p| !p.starts_with('/') || p.ends_with('/')) {
            err(format!("{name}: file \"{path}\" needs an absolute path"));
        }
        for family in Family::ALL {
            if node.gateways.iter().filter(|g| Family::of(**g) == family).count() > 1 {
                err(format!("{name}: more than one {family} gateway"));
            }
        }
    }

    let mut link_names = HashSet::new();
    for link in &t.links {
        let l = &link.name;
        if !link_names.insert(l) {
            err(format!("two links are called {l}"));
        }
        if !is_name(l) {
            err(format!("link name \"{l}\": use lowercase letters, digits and '-'"));
        }
        if link.kind == LinkKind::Cable && link.members.len() != 2 {
            err(format!("{l}: a cable joins exactly two nodes, this one has {}", link.members.len()));
        }
        if link.subnets.is_empty() {
            err(format!("{l}: needs a subnet"));
        }
        for family in Family::ALL {
            if link.subnets.iter().filter(|s| Family::of_net(**s) == family).count() > 1 {
                err(format!("{l}: a link has at most one {family} subnet"));
            }
        }
        let mut seen = HashSet::new();
        let mut used = HashSet::new();
        for m in &link.members {
            let n = &m.node;
            let Some(node) = t.nodes.get(n) else {
                err(format!("{l}: no node called {n}"));
                continue;
            };
            if !seen.insert(n) {
                err(format!("{l}: {n} is attached twice"));
            }
            for a in &m.addresses {
                let family = Family::of(*a);
                if !node.speaks(family) {
                    err(format!("{l}: {n} does not speak {family}, but is given {a}"));
                }
                match link.subnet(family) {
                    None => err(format!("{l}: {a} is given to {n}, but the link has no {family} subnet")),
                    Some(s) if !s.contains(a) => err(format!("{l}: {a} is not in {s}")),
                    Some(s) if !usable(s).contains(&to_int(*a)) => {
                        let what = if family == Family::V4 { "network or broadcast" } else { "all-routers" };
                        err(format!("{l}: {a} is the {what} address of {s}"));
                    }
                    Some(_) => {}
                }
                if !used.insert(a) {
                    err(format!("{l}: {a} is used twice"));
                }
            }
            for family in Family::ALL {
                if m.addresses.iter().filter(|a| Family::of(**a) == family).count() > 1 {
                    err(format!("{l}: {n} has more than one {family} address"));
                }
            }
        }
    }

    for (i, a) in t.links.iter().enumerate() {
        for b in &t.links[i + 1..] {
            for (x, y) in a.subnets.iter().flat_map(|x| b.subnets.iter().map(move |y| (x, y))) {
                if x.contains(y) || y.contains(x) {
                    err(format!("{} ({x}) overlaps {} ({y})", a.name, b.name));
                }
            }
        }
    }

    for link in &t.links {
        let l = &link.name;
        if link.members.len() + usize::from(link.external) < 2 {
            out.push(Diagnostic::warning(format!("{l} has fewer than two members")));
        }
        for m in &link.members {
            if let Some(node) = t.nodes.get(&m.node)
                && let [family] = node.families[..]
                && link.subnet(family).is_none()
            {
                let n = &m.node;
                out.push(Diagnostic::warning(format!(
                    "{n} speaks only {family}, but {l} has no {family} subnet"
                )));
            }
        }
    }
    for name in t.nodes.keys().filter(|n| !t.links.iter().any(|l| l.has(n))) {
        out.push(Diagnostic::warning(format!("{name} is not connected to anything")));
    }
    out
}

type Addresses = HashMap<(String, String), Vec<IpNet>>;

/// Routers first, then hosts, each in the order written, from the bottom of the subnet up. With
/// both families in step, a node's last digits match: 10.0.1.2 and 2001:db8:1::2.
fn allocate(t: &Topology, diagnostics: &mut Vec<Diagnostic>) -> Addresses {
    let mut out = Addresses::new();
    for link in &t.links {
        let mut order: Vec<_> = link.members.iter().collect();
        order.sort_by_key(|m| t.nodes[&m.node].kind != Kind::Router);
        for family in Family::ALL {
            let Some(subnet) = link.subnet(family) else { continue };
            let taken: HashSet<IpAddr> =
                link.members.iter().flat_map(|m| m.addresses.iter().copied()).collect();
            let mut free = usable(subnet).map(|n| to_addr(family, n)).filter(|a| !taken.contains(a));
            for m in order.iter().filter(|m| t.nodes[&m.node].speaks(family)) {
                let written = m.addresses.iter().copied().find(|a| Family::of(*a) == family);
                let Some(addr) = written.or_else(|| free.next()) else {
                    diagnostics.push(Diagnostic::error(format!(
                        "{}: {subnet} has no address left for {}",
                        link.name, m.node
                    )));
                    continue;
                };
                let net = IpNet::new(addr, subnet.prefix_len()).expect("the subnet's own prefix");
                out.entry((link.name.clone(), m.node.clone())).or_default().push(net);
            }
        }
    }
    out
}

fn plan_node(t: &Topology, name: &str, addresses: &Addresses, diagnostics: &mut Vec<Diagnostic>) -> PlanNode {
    let node = &t.nodes[name];
    let links: Vec<&Link> = t.links.iter().filter(|l| l.has(name)).collect();
    let on = |link: &Link, node: &str| -> Vec<IpNet> {
        addresses.get(&(link.name.clone(), node.to_string())).cloned().unwrap_or_default()
    };
    let interfaces: Vec<PlanInterface> = links
        .iter()
        .enumerate()
        .map(|(i, l)| PlanInterface { name: format!("eth{i}"), link: l.name.clone(), addresses: on(l, name) })
        .collect();

    let mut routes = Vec::new();
    for family in Family::ALL {
        let everything = family.everything();
        if node.routes.iter().any(|r| r.dest == everything) {
            continue;
        }
        let written = node.gateways.iter().copied().find(|g| Family::of(*g) == family);
        let router = || {
            let mut others = links.iter().flat_map(|l| l.members.iter().map(move |m| (l, m)));
            others.find_map(|(l, m)| {
                let mine = on(l, name).iter().any(|a| Family::of_net(*a) == family);
                (mine && t.nodes[&m.node].kind == Kind::Router)
                    .then(|| on(l, &m.node).into_iter().find(|a| Family::of_net(*a) == family))
                    .flatten()
                    .map(|a| a.addr())
            })
        };
        let outside =
            || links.iter().find(|l| l.external && on(l, name).iter().any(|a| Family::of_net(*a) == family));
        let via = if let Some(g) = written {
            Via::Address(g)
        } else if let Some(r) = (node.kind != Kind::Router).then(router).flatten() {
            Via::Address(r)
        } else if let Some(l) = outside() {
            Via::Outside(l.name.clone())
        } else {
            let has_address = interfaces.iter().any(|i| i.address(family).is_some());
            if node.kind != Kind::Router && has_address {
                diagnostics.push(Diagnostic::warning(format!(
                    "{name} has no router on its links for {family}, so it reaches only its own subnets"
                )));
            }
            continue;
        };
        routes.push(PlanRoute { dest: everything, via });
    }
    routes.extend(node.routes.iter().map(|r| PlanRoute { dest: r.dest, via: Via::Address(r.via) }));

    for route in &routes {
        if let Via::Address(via) = route.via
            && !interfaces.iter().flat_map(|i| &i.addresses).any(|a| a.contains(&via))
        {
            diagnostics
                .push(Diagnostic::error(format!("{name}: \"{route}\": {via} is not on any of its links")));
        }
    }

    let masquerade = match node.kind {
        Kind::Router => {
            links.iter().zip(&interfaces).filter(|(l, _)| l.external).map(|(_, i)| i.name.clone()).collect()
        }
        Kind::Host | Kind::Server => Vec::new(),
    };
    let image = node.image.clone().or_else(|| t.images.get(&node.kind).cloned());
    let mut files = match node.routing {
        Routing::Ospf => ospf_files(t, name, &links, &interfaces, &routes),
        Routing::Static => IndexMap::new(),
    };
    // Someone else's image may run another program, and have no place for this file.
    if node.kind == Kind::Server && image.is_none() {
        files.insert(caddy::CONFIG.into(), caddy::file(name));
    }
    files.extend(node.files.clone());
    PlanNode {
        name: name.to_string(),
        kind: node.kind,
        image: image.unwrap_or_else(|| default_image(node.kind).to_string()),
        interfaces,
        routes,
        masquerade,
        files,
    }
}

fn ospf_files(
    t: &Topology,
    name: &str,
    links: &[&Link],
    interfaces: &[PlanInterface],
    routes: &[PlanRoute],
) -> IndexMap<String, String> {
    let speaks_ospf = |n: &str| t.nodes[n].routing == Routing::Ospf;
    let ospf: Vec<_> = links
        .iter()
        .zip(interfaces)
        .filter(|(l, _)| !l.external)
        .map(|(l, i)| frr::OspfInterface {
            name: &i.name,
            link: &l.name,
            v4: i.address(Family::V4).is_some(),
            v6: i.address(Family::V6).is_some(),
            point_to_point: l.kind == LinkKind::Cable,
            passive: !l.members.iter().any(|m| m.node != name && speaks_ospf(&m.node)),
        })
        .collect();
    let leaves = |family| routes.iter().any(|r| r.family() == family && matches!(r.via, Via::Outside(_)));
    let originate = frr::Originate { v4: leaves(Family::V4), v6: leaves(Family::V6) };
    let number = t.nodes.keys().filter(|n| speaks_ospf(n)).position(|n| n == name).unwrap_or(0) + 1;
    frr::ospf_files(name, number, &ospf, originate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_of(text: &str) -> Plan {
        plan(&text.parse().unwrap())
    }

    fn ok(text: &str) -> Plan {
        let p = plan_of(text);
        assert!(p.is_ok(), "{:?}", p.diagnostics);
        p
    }

    fn messages(p: &Plan) -> String {
        p.diagnostics.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")
    }

    fn addrs(p: &Plan, node: &str) -> Vec<String> {
        p.node(node).unwrap().interfaces.iter().flat_map(|i| &i.addresses).map(|a| a.to_string()).collect()
    }

    fn routes(p: &Plan, node: &str) -> Vec<String> {
        p.node(node).unwrap().routes.iter().map(|r| r.to_string()).collect()
    }

    const DEMO: &str = include_str!("../../examples/demo.toml");

    #[test]
    fn every_node_has_a_name_for_every_other_and_the_nearest_address() {
        let p = plan(&include_str!("../../examples/ring.toml").parse().unwrap());
        let of = |asks: &str, name: &str| -> Vec<String> {
            let all = p.names(asks).into_iter();
            all.filter(|(n, _)| *n == name).map(|(_, a)| a.to_string()).collect()
        };
        assert_eq!(of("pc1", "srv"), ["10.80.3.2", "2001:db8:803::2"]);
        // r3 has three addresses of each kind. The one on a shared link needs no way there.
        assert_eq!(of("r1", "r3"), ["10.80.13.2", "2001:db8:813::2"]);
        assert_eq!(of("r2", "r3"), ["10.80.23.2", "2001:db8:823::2"]);
        assert!(of("pc1", "pc1").is_empty(), "the engine writes that one");
        assert!(p.names("nobody").is_empty());

        let p = plan(&include_str!("../../examples/old-and-new.toml").parse().unwrap());
        let new: Vec<_> = p.names("old").into_iter().filter(|(n, _)| *n == "new").collect();
        assert!(matches!(new[..], [(_, IpAddr::V6(_))]), "a name says what there is, not what can be used");
    }

    #[test]
    fn routers_get_the_low_address_of_both_families() {
        let p = ok(DEMO);
        assert_eq!(addrs(&p, "r1"), ["10.0.1.1/24", "2001:db8:1::1/64", "10.0.2.1/24", "2001:db8:2::1/64"]);
        assert_eq!(addrs(&p, "pc1"), ["10.0.1.2/24", "2001:db8:1::2/64"]);
        assert_eq!(p.node("r1").unwrap().interfaces[1].name, "eth1");
    }

    #[test]
    fn a_host_finds_a_default_router_per_family() {
        let p = ok(DEMO);
        assert_eq!(routes(&p, "pc2"), ["default via 10.0.2.1", "default via 2001:db8:2::1"]);
        assert!(routes(&p, "r1").is_empty());
    }

    #[test]
    fn a_node_joins_only_the_families_it_speaks() {
        let p = ok("name='t'\n[nodes]\nold={ip='ipv4'}\nnew={ip='ipv6'}\nr={kind='router'}\n\
                    [[links]]\nname='lan'\nsubnet=['10.0.0.0/24','2001:db8::/64']\nmembers=['old','new','r']");
        assert_eq!(addrs(&p, "old"), ["10.0.0.2/24"]);
        assert_eq!(addrs(&p, "new"), ["2001:db8::2/64"]);
        assert_eq!(routes(&p, "old"), ["default via 10.0.0.1"]);
        assert_eq!(routes(&p, "new"), ["default via 2001:db8::1"]);
    }

    #[test]
    fn point_to_point_subnets_use_every_address() {
        let p = ok("name='t'\n[nodes]\na={kind='router'}\nb={kind='router'}\n\
                    [[links]]\nsubnet=['10.0.0.0/31','2001:db8::/127']\nmembers=['a','b']");
        assert_eq!(addrs(&p, "a"), ["10.0.0.0/31", "2001:db8::/127"]);
        assert_eq!(addrs(&p, "b"), ["10.0.0.1/31", "2001:db8::1/127"]);
    }

    #[test]
    fn allocation_steps_around_written_addresses_and_can_run_out() {
        let p = ok(
            "name='t'\n[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.0.0.1',b='auto'}",
        );
        assert_eq!(addrs(&p, "b"), ["10.0.0.2/24"]);
        let p = plan_of(
            "name='t'\n[nodes]\na={}\nb={}\nc={}\n[[links]]\nsubnet='10.0.0.0/30'\nmembers=['a','b','c']",
        );
        assert!(messages(&p).contains("no address left for c"));
        assert!(p.nodes.is_empty());
    }

    #[test]
    fn ipv4_can_ride_over_an_ipv6_only_link() {
        let p = ok(
            "name='t'\n[nodes]\na={}\nr={kind='router',routes=['10.0.9.0/24 via 2001:db8:f::2']}\ns={kind='router'}\n\
                    [[links]]\nsubnet='10.0.1.0/24'\nmembers=['a','r']\n\
                    [[links]]\nsubnet='2001:db8:f::/64'\nmembers=['r','s']",
        );
        assert_eq!(routes(&p, "r"), ["10.0.9.0/24 via 2001:db8:f::2"]);
        assert_eq!(addrs(&p, "s"), ["2001:db8:f::2/64"]);
    }

    #[test]
    fn an_external_link_gives_a_router_a_way_out_and_nat() {
        let p = ok("name='t'\n[nodes]\npc={}\nr={kind='router'}\n\
                    [[links]]\nsubnet='10.0.1.0/24'\nmembers=['pc','r']\n\
                    [[links]]\nname='wan'\nexternal=true\nsubnet=['10.0.2.0/24','2001:db8:2::/64']\nmembers=['r']");
        let r = p.node("r").unwrap();
        assert_eq!(r.routes.len(), 2);
        assert_eq!(r.routes[0].via, Via::Outside("wan".into()));
        assert_eq!(r.masquerade, ["eth1"]);
        assert_eq!(routes(&p, "pc"), ["default via 10.0.1.1"]);
        assert!(!messages(&p).contains("fewer than two"), "one member and the world is a real link");
    }

    #[test]
    fn mistakes_are_named() {
        let cases = [
            ("[nodes]\na={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','zz']", "no node called zz"),
            ("[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','a']", "attached twice"),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.0.0.255',b='auto'}",
                "broadcast",
            ),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.9.0.1',b='auto'}",
                "not in",
            ),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.0.0.1',b='10.0.0.1'}",
                "used twice",
            ),
            (
                "[nodes]\na={}\nb={}\nc={}\n[[links]]\nkind='cable'\nsubnet='10.0.0.0/24'\nmembers=['a','b','c']",
                "exactly two",
            ),
            ("[nodes]\na={}\nb={}\n[[links]]\nmembers=['a','b']", "needs a subnet"),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nsubnet=['10.0.0.0/24','10.1.0.0/24']\nmembers=['a','b']",
                "at most one IPv4 subnet",
            ),
            (
                "[nodes]\na={routes=['10.5.0.0/16 via 10.1.1.1']}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','b']",
                "not on any of its links",
            ),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','b']\n[[links]]\nname='x'\nsubnet='10.0.0.0/25'\nmembers=['a','b']",
                "overlaps",
            ),
            (
                "[nodes]\na={}\nb={}\n[[links]]\nname='x'\nsubnet='10.0.0.0/24'\nmembers=['a','b']\n[[links]]\nname='x'\nsubnet='10.1.0.0/24'\nmembers=['a','b']",
                "two links are called x",
            ),
            ("[nodes]\nA={}", "lowercase"),
            ("[nodes]\na={files={'etc/x'='y'}}", "absolute path"),
            (
                "[nodes]\na={ip='ipv6'}\nb={}\n[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.0.0.4',b='auto'}",
                "does not speak IPv4",
            ),
        ];
        for (text, want) in cases {
            let p = plan_of(&format!("name='t'\n{text}"));
            assert!(!p.is_ok() && messages(&p).contains(want), "{want:?} missing from:\n{}", messages(&p));
        }
    }

    #[test]
    fn oddities_are_warnings() {
        let p = ok("name='t'\n[nodes]\na={}\nb={}\nc={}\nd={ip='ipv6'}\n\
                    [[links]]\nsubnet=['10.0.0.0/24','2001:db8::/64']\nmembers=['a','b']\n\
                    [[links]]\nname='v4'\nsubnet='10.1.0.0/24'\nmembers=['b','d']");
        let m = messages(&p);
        assert!(m.contains("c is not connected"), "{m}");
        assert!(m.contains("a has no router on its links for IPv6"), "{m}");
        assert!(m.contains("d speaks only IPv6, but v4 has no IPv6 subnet"), "{m}");
    }

    #[test]
    fn images_come_from_the_node_then_the_lab_then_the_project() {
        let p = ok(
            "name='t'\n[images]\nrouter='lab:1'\n[nodes]\na={}\nb={kind='router'}\nc={kind='router',image='node:1'}\n\
                    [[links]]\nname='l'\nsubnet='10.0.0.0/24'\nmembers=['a','b','c']",
        );
        let images: Vec<_> = p.nodes.iter().map(|n| n.image.as_str()).collect();
        assert_eq!(images, ["ghcr.io/fwilhe2/networking-lab-base:trixie", "lab:1", "node:1"]);
    }

    #[test]
    fn a_server_is_a_host_with_a_web_page_that_can_be_replaced() {
        let text = r#"
            name = "t"
            [nodes]
            r1 = { kind = "router" }
            web = { kind = "server" }
            own = { kind = "server", files = { "/etc/caddy/Caddyfile" = "mine" } }
            other = { kind = "server", image = "nginx" }
            [[links]]
            subnet = ["10.0.0.0/24", "2001:db8::/64"]
            members = ["r1", "web", "own", "other"]
        "#;
        let p = ok(text);
        let web = p.node("web").unwrap();
        assert_eq!(web.image, default_image(Kind::Server));
        assert_eq!(web.routes.len(), 2, "one default route per IP version: {:?}", web.routes);
        assert!(web.masquerade.is_empty());
        let config = &web.files[caddy::CONFIG];
        assert!(config.contains(":80 {") && config.contains("This is web."), "{config}");
        assert_eq!(p.node("own").unwrap().files[caddy::CONFIG], "mine");
        assert!(p.node("other").unwrap().files.is_empty(), "another image is not configured by Caddy's file");
        let mine = ok(&format!("{text}\n[images]\nserver = 'mine'"));
        assert!(mine.node("web").unwrap().files.is_empty());
    }
}

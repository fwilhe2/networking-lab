// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Topology in, plan out: every address and route settled, still nothing about an engine.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use indexmap::IndexMap;
use ipnet::IpNet;
use serde::Serialize;

use crate::lan::{Lan, is_switch, is_switched, lans};
use crate::topology::{Dhcp, Family, Kind, Link, LinkKind, Routing, Topology, is_name};
use crate::{caddy, dnsmasq, frr};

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

/// The VLANs on a cable with a switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Port {
    /// The VLAN of frames without a tag.
    pub untagged: Option<u16>,
    pub tagged: Vec<u16>,
}

impl Port {
    /// What the ends of a link with a switch are like.
    pub fn of(link: &Link) -> Port {
        Port { untagged: link.untagged(), tagged: link.vlans.clone() }
    }

    pub fn is_trunk(&self) -> bool {
        !self.tagged.is_empty()
    }
}

impl fmt::Display for Port {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let list = self.tagged.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
        match (self.untagged, self.tagged.len()) {
            (Some(v), 0) => write!(f, "VLAN {v}"),
            (Some(v), _) => write!(f, "trunk {list}, native {v}"),
            (None, _) => write!(f, "trunk {list}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanInterface {
    /// `eth0`, `eth1`, … in the order the links are written. A leg in a tagged VLAN is called
    /// after the interface it is on: `eth0.10`.
    pub name: String,
    pub link: String,
    /// At most one per family, IPv4 first.
    pub addresses: Vec<IpNet>,
    /// The VLAN whose tag its frames carry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<u16>,
    /// Set on a switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<Port>,
    /// Those with the same one hear each other. None where nothing is said without a tag. Not in
    /// the digest of a node: it is about the others.
    #[serde(skip)]
    pub lan: Option<String>,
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
    /// A switch's priority in the spanning tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
    /// A client has the planned addresses once it was given them, and its routes too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dhcp: Option<Dhcp>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub run: Vec<String>,
}

impl PlanNode {
    /// Where its cable goes in. What it has in the VLANs on that cable is not meant.
    pub fn interface_on(&self, link: &str) -> Option<&PlanInterface> {
        self.interfaces.iter().find(|i| i.link == link)
    }

    /// Where it is part of a broadcast domain.
    pub fn interface_in(&self, lan: &str) -> Option<&PlanInterface> {
        self.interfaces.iter().find(|i| i.lan.as_deref() == Some(lan))
    }

    /// Whether they hear each other without a router.
    fn hears(&self, other: &PlanInterface) -> bool {
        other.lan.as_deref().is_some_and(|l| self.interface_in(l).is_some())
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
    /// None on a link with a switch, which only carries frames.
    pub subnets: Vec<IpNet>,
    pub external: bool,
    /// Set on a link with a switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<Port>,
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
    /// gets those where both hear each other, or else the first of each kind.
    pub fn names(&self, node: &str) -> Vec<(&str, IpAddr)> {
        let Some(me) = self.node(node).filter(|n| n.kind != Kind::Switch) else { return Vec::new() };
        let mut out = Vec::new();
        for other in self.nodes.iter().filter(|n| n.name != node) {
            for family in Family::ALL {
                let shared = other.interfaces.iter().filter(|i| me.hears(i));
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
        // A switch is a bridge in the kernel, which `ip` and `bridge` set up.
        Kind::Host | Kind::Switch => "ghcr.io/fwilhe2/networking-lab-base:trixie",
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
    let lans = lans(topology);
    let mut plan = Plan {
        lab: topology.name.clone(),
        networks: Vec::new(),
        nodes: Vec::new(),
        diagnostics: validate(topology, &lans),
    };
    if !plan.is_ok() {
        return plan;
    }
    let addresses = allocate(topology, &lans, &mut plan.diagnostics);
    let nodes = topology
        .nodes
        .keys()
        .map(|name| plan_node(topology, &lans, name, &addresses, &mut plan.diagnostics))
        .collect();
    if plan.is_ok() {
        plan.nodes = nodes;
        plan.networks = topology
            .links
            .iter()
            .map(|l| PlanNetwork {
                name: l.name.clone(),
                kind: l.kind,
                subnets: match is_switched(topology, l) {
                    true => Vec::new(),
                    false => Family::ALL.iter().filter_map(|f| l.subnet(*f)).collect(),
                },
                external: l.external,
                port: is_switched(topology, l).then(|| Port::of(l)),
            })
            .collect();
    }
    plan
}

fn validate(t: &Topology, lans: &[Lan]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut err = |m: String| out.push(Diagnostic::error(m));

    for (name, node) in &t.nodes {
        if !is_name(name) {
            err(format!("node name \"{name}\": use lowercase letters, digits and '-'"));
        }
        if node.routing == Routing::Ospf && node.kind != Kind::Router {
            err(format!("{name}: only a router can run OSPF"));
        }
        if node.kind == Kind::Switch {
            if !node.gateways.is_empty() || !node.routes.is_empty() {
                err(format!("{name}: a switch has no addresses, so it has no routes or gateways"));
            }
            // The protocol keeps the lower bits for itself.
            if node.priority.is_some_and(|p| p % 4096 != 0) {
                err(format!("{name}: a spanning tree priority is a multiple of 4096, from 0 to 61440"));
            }
        }
        match node.dhcp {
            // A host learns its IPv6 router from the router itself, so another node could only
            // give out half of what is needed.
            Some(Dhcp::Server) if node.kind != Kind::Router => {
                err(format!("{name}: only a router can hand out addresses"));
            }
            Some(Dhcp::Client) if !matches!(node.kind, Kind::Host | Kind::Server) => {
                err(format!("{name}: a {} does not ask for its addresses", node.kind.id()));
            }
            Some(Dhcp::Client) if !node.gateways.is_empty() || !node.routes.is_empty() => {
                err(format!("{name}: it is told its routes by whoever gives it its addresses"));
            }
            _ => {}
        }
        if node.kind != Kind::Switch && node.priority.is_some() {
            err(format!("{name}: only a switch has a spanning tree priority"));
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
    for (index, link) in t.links.iter().enumerate() {
        let l = &link.name;
        let switched = is_switched(t, link);
        if !link_names.insert(l) {
            err(format!("two links are called {l}"));
        }
        if !is_name(l) {
            err(format!("link name \"{l}\": use lowercase letters, digits and '-'"));
        }
        if link.kind == LinkKind::Cable && link.members.len() != 2 {
            err(format!("{l}: a cable joins exactly two nodes, this one has {}", link.members.len()));
        }
        let mut vlans = HashSet::new();
        for v in link.vlan.iter().chain(&link.vlans) {
            if !(1..=4094).contains(v) {
                err(format!("{l}: {v} is not a VLAN; they go from 1 to 4094"));
            }
            if !vlans.insert(v) {
                err(format!("{l}: VLAN {v} is there twice, and frames either carry its tag or do not"));
            }
        }
        if !switched {
            if !vlans.is_empty() {
                err(format!("{l}: only a link with a switch has VLANs"));
            }
            if link.subnets.is_empty() {
                err(format!("{l}: needs a subnet"));
            }
        } else if link.external {
            err(format!("{l}: a switch cannot lead out of the lab; put a router in between"));
        }
        if link.untagged().is_none() && !link.subnets.is_empty() {
            err(format!(
                "{l}: a trunk carries several VLANs, so write the subnet on a link that is in one of them"
            ));
        }
        for family in Family::ALL {
            if link.subnets.iter().filter(|s| Family::of_net(**s) == family).count() > 1 {
                err(format!("{l}: a link has at most one {family} subnet"));
            }
        }
        let mut seen = HashSet::new();
        for m in &link.members {
            let n = &m.node;
            let Some(node) = t.nodes.get(n) else {
                err(format!("{l}: no node called {n}"));
                continue;
            };
            if !seen.insert(n) {
                err(format!("{l}: {n} is attached twice"));
            }
            if node.kind == Kind::Switch {
                if !m.addresses.is_empty() {
                    err(format!("{l}: {n} is a switch and has no address"));
                }
                continue;
            }
            let here: Vec<&Lan> = lans.iter().filter(|lan| lan.place(index).is_some()).collect();
            for a in &m.addresses {
                let family = Family::of(*a);
                if !node.speaks(family) {
                    err(format!("{l}: {n} does not speak {family}, but is given {a}"));
                }
                let subnets: Vec<IpNet> = here.iter().filter_map(|lan| lan.subnet(t, family)).collect();
                match subnets.iter().find(|s| s.contains(a)) {
                    None if subnets.is_empty() => {
                        err(format!("{l}: {a} is given to {n}, but the link has no {family} subnet"));
                    }
                    None => {
                        let list = subnets.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(" or ");
                        err(format!("{l}: {a} is not in {list}"));
                    }
                    Some(s) if !usable(*s).contains(&to_int(*a)) => {
                        let what = if family == Family::V4 { "network or broadcast" } else { "all-routers" };
                        err(format!("{l}: {a} is the {what} address of {s}"));
                    }
                    Some(_) => {}
                }
            }
            for lan in here {
                for subnet in Family::ALL.iter().filter_map(|f| lan.subnet(t, *f)) {
                    if m.addresses.iter().filter(|a| subnet.contains(*a)).count() > 1 {
                        err(format!("{l}: {n} has more than one {} address", Family::of_net(subnet)));
                    }
                }
            }
        }
    }

    for lan in lans {
        let title = lan.title(t);
        let mut used = HashSet::new();
        for a in lan.places.iter().flat_map(|p| &t.links[p.link].members).flat_map(|m| &m.addresses) {
            // On a trunk it may be one of another VLAN, which is looked at in its turn.
            let mine = Family::ALL.iter().any(|f| lan.subnet(t, *f).is_some_and(|s| s.contains(a)));
            if mine && !used.insert(a) {
                err(format!("{title}: {a} is used twice"));
            }
        }
        if lan.vlan.is_none() {
            continue;
        }
        for family in Family::ALL {
            let written = lan.untagged(t).filter_map(|l| Some((&l.name, l.subnet(family)?)));
            let written: Vec<_> = written.collect();
            if let Some((other, b)) = written.iter().find(|(_, s)| *s != written[0].1) {
                let (first, a) = written[0];
                err(format!(
                    "{first} ({a}) and {other} ({b}) are joined by a switch, in one VLAN. It has one \
                     {family} subnet, or they need two VLANs"
                ));
            }
        }
        let ends = lan.places.iter().flat_map(|p| &t.links[p.link].members);
        let mut ends = ends.filter(|m| t.nodes.contains_key(&m.node) && !is_switch(t, &m.node));
        if let Some(end) = ends.next()
            && Family::ALL.iter().all(|f| lan.subnet(t, *f).is_none())
        {
            err(match lan.untagged(t).next() {
                Some(l) => format!("{title}: needs a subnet, written on {} say", l.name),
                None => format!(
                    "{title}: {} is in it, but no link has it without a tag, so its subnet cannot be written",
                    end.node
                ),
            });
        }
    }

    for (i, a) in lans.iter().enumerate() {
        for b in &lans[i + 1..] {
            let of =
                |lan: &Lan| Family::ALL.map(|f| lan.subnet(t, f)).into_iter().flatten().collect::<Vec<_>>();
            let (ours, theirs) = (of(a), of(b));
            for (x, y) in ours.iter().flat_map(|x| theirs.iter().map(move |y| (x, y))) {
                if x.contains(y) || y.contains(x) {
                    err(format!("{} ({x}) overlaps {} ({y})", a.title(t), b.title(t)));
                }
            }
        }
    }

    for (index, link) in t.links.iter().enumerate() {
        let l = &link.name;
        if link.members.len() + usize::from(link.external) < 2 {
            out.push(Diagnostic::warning(format!("{l} has fewer than two members")));
        }
        for m in link.members.iter().filter(|m| !is_switch(t, &m.node)) {
            if let Some(node) = t.nodes.get(&m.node)
                && let [family] = node.families[..]
                && !lans.iter().any(|lan| lan.place(index).is_some() && lan.subnet(t, family).is_some())
            {
                let n = &m.node;
                out.push(Diagnostic::warning(format!(
                    "{n} speaks only {family}, but {l} has no {family} subnet"
                )));
            }
        }
    }
    let dhcp = |n: &str, what| t.nodes.get(n).is_some_and(|n| n.dhcp == Some(what));
    for lan in lans {
        let on = || lan.places.iter().flat_map(|p| &t.links[p.link].members).map(|m| m.node.as_str());
        if !on().any(|n| dhcp(n, Dhcp::Server)) {
            out.extend(on().filter(|n| dhcp(n, Dhcp::Client)).map(|n| {
                let title = lan.title(t);
                Diagnostic::warning(format!(
                    "{n} asks for an address, but no router on {title} hands them out"
                ))
            }));
        }
    }
    for name in t.nodes.keys().filter(|n| !t.links.iter().any(|l| l.has(n))) {
        out.push(Diagnostic::warning(format!("{name} is not connected to anything")));
    }
    out
}

/// By domain, link and node.
type Addresses = HashMap<(String, String, String), Vec<IpNet>>;

/// Routers first, then hosts, each in the order written, from the bottom of the subnet up. With
/// both families in step, a node's last digits match: 10.0.1.2 and 2001:db8:1::2.
fn allocate(t: &Topology, lans: &[Lan], diagnostics: &mut Vec<Diagnostic>) -> Addresses {
    let mut out = Addresses::new();
    for lan in lans {
        let on = |link: &'_ usize| t.links[*link].members.iter().filter(|m| !is_switch(t, &m.node));
        let links: Vec<usize> = lan.places.iter().map(|p| p.link).collect();
        let mut order: Vec<_> = links.iter().flat_map(|l| on(l).map(|m| (&t.links[*l].name, m))).collect();
        order.sort_by_key(|(_, m)| t.nodes[&m.node].kind != Kind::Router);
        for family in Family::ALL {
            let Some(subnet) = lan.subnet(t, family) else { continue };
            let taken: HashSet<IpAddr> =
                order.iter().flat_map(|(_, m)| m.addresses.iter().copied()).collect();
            let mut free = usable(subnet).map(|n| to_addr(family, n)).filter(|a| !taken.contains(a));
            for (link, m) in order.iter().filter(|(_, m)| t.nodes[&m.node].speaks(family)) {
                let written = m.addresses.iter().copied().find(|a| subnet.contains(a));
                let Some(addr) = written.or_else(|| free.next()) else {
                    diagnostics.push(Diagnostic::error(format!(
                        "{}: {subnet} has no address left for {}",
                        lan.title(t),
                        m.node
                    )));
                    continue;
                };
                let net = IpNet::new(addr, subnet.prefix_len()).expect("the subnet's own prefix");
                let place = (lan.name.clone(), link.to_string(), m.node.clone());
                out.entry(place).or_default().push(net);
            }
        }
    }
    out
}

/// One interface for each cable, and on a trunk one more for each VLAN with a tag.
fn interfaces(t: &Topology, lans: &[Lan], name: &str, addresses: &Addresses) -> Vec<PlanInterface> {
    let mut out = Vec::new();
    let links = t.links.iter().enumerate().filter(|(_, l)| l.has(name));
    for (nth, (index, link)) in links.enumerate() {
        let cable = PlanInterface {
            name: format!("eth{nth}"),
            link: link.name.clone(),
            addresses: Vec::new(),
            tag: None,
            port: None,
            lan: None,
        };
        if is_switch(t, name) {
            out.push(PlanInterface { port: Some(Port::of(link)), ..cable });
            continue;
        }
        let here = |tagged: bool| {
            lans.iter().filter_map(move |lan| {
                lan.place(index).filter(|p| p.tag.is_some() == tagged).map(|p| (lan, p))
            })
        };
        let on = |lan: &Lan| {
            let place = (lan.name.clone(), link.name.clone(), name.to_string());
            addresses.get(&place).cloned().unwrap_or_default()
        };
        let plain = here(false).next().map(|(lan, _)| lan);
        out.push(PlanInterface {
            addresses: plain.map(on).unwrap_or_default(),
            lan: plain.map(|lan| lan.name.clone()),
            ..cable.clone()
        });
        let mut legs: Vec<_> = here(true).filter_map(|(lan, p)| Some((p.tag?, lan))).collect();
        legs.sort_by_key(|(tag, _)| *tag);
        out.extend(legs.into_iter().map(|(tag, lan)| PlanInterface {
            name: format!("{}.{tag}", cable.name),
            addresses: on(lan),
            tag: Some(tag),
            lan: Some(lan.name.clone()),
            ..cable.clone()
        }));
    }
    out
}

fn plan_node(
    t: &Topology,
    lans: &[Lan],
    name: &str,
    addresses: &Addresses,
    diagnostics: &mut Vec<Diagnostic>,
) -> PlanNode {
    let node = &t.nodes[name];
    let interfaces = interfaces(t, lans, name, addresses);
    let link_of = |i: &PlanInterface| t.links.iter().find(|l| l.name == i.link).expect("its own link");

    let mut routes = Vec::new();
    for family in Family::ALL {
        let everything = family.everything();
        if node.routes.iter().any(|r| r.dest == everything) {
            continue;
        }
        let written = node.gateways.iter().copied().find(|g| Family::of(*g) == family);
        let mine = || interfaces.iter().filter(|i| i.address(family).is_some());
        let router = || {
            mine().find_map(|i| {
                let lan = lans.iter().find(|l| Some(&l.name) == i.lan.as_ref())?;
                let others = lan.places.iter().flat_map(|p| {
                    let link = &t.links[p.link];
                    link.members.iter().map(move |m| (link, m))
                });
                let mut routers = others.filter(|(_, m)| t.nodes[&m.node].kind == Kind::Router);
                routers.find_map(|(link, m)| {
                    let place = (lan.name.clone(), link.name.clone(), m.node.clone());
                    addresses.get(&place)?.iter().find(|a| Family::of_net(**a) == family).map(|a| a.addr())
                })
            })
        };
        let outside = || mine().map(link_of).find(|l| l.external);
        let via = if let Some(g) = written {
            Via::Address(g)
        } else if node.dhcp == Some(Dhcp::Client) {
            // It is told.
            continue;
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
        Kind::Router => interfaces.iter().filter(|i| link_of(i).external).map(|i| i.name.clone()).collect(),
        Kind::Host | Kind::Server | Kind::Switch => Vec::new(),
    };
    let image = node.image.clone().or_else(|| t.images.get(&node.kind).cloned());
    let mut files = match node.routing {
        Routing::Ospf => ospf_files(t, lans, name, &interfaces, &routes),
        Routing::Static => IndexMap::new(),
    };
    // Someone else's image may run another program, and have no place for this file.
    if node.kind == Kind::Server && image.is_none() {
        files.insert(caddy::CONFIG.into(), caddy::file(name));
    }
    if node.dhcp == Some(Dhcp::Server) {
        files.insert(dnsmasq::CONFIG.into(), dhcp_file(t, lans, &interfaces, addresses));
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
        priority: node.priority,
        dhcp: node.dhcp,
        run: node.run.clone(),
    }
}

fn dhcp_file(t: &Topology, lans: &[Lan], interfaces: &[PlanInterface], addresses: &Addresses) -> String {
    let mut subnets = Vec::new();
    for i in interfaces {
        let Some(lan) = lans.iter().find(|l| Some(&l.name) == i.lan.as_ref()) else { continue };
        let mut clients = Vec::new();
        for link in lan.places.iter().map(|p| &t.links[p.link]) {
            for m in link.members.iter().filter(|m| t.nodes[&m.node].dhcp == Some(Dhcp::Client)) {
                let place = (lan.name.clone(), link.name.clone(), m.node.clone());
                clients.extend(addresses.get(&place).map(|a| (m.node.as_str(), a.clone())));
            }
        }
        if !clients.is_empty() {
            subnets.push(dnsmasq::Subnet { interface: &i.name, addresses: &i.addresses, clients });
        }
    }
    dnsmasq::file(&subnets)
}

fn ospf_files(
    t: &Topology,
    lans: &[Lan],
    name: &str,
    interfaces: &[PlanInterface],
    routes: &[PlanRoute],
) -> IndexMap<String, String> {
    let speaks_ospf = |n: &str| t.nodes[n].routing == Routing::Ospf;
    let mut ospf = Vec::new();
    for i in interfaces {
        let link = t.links.iter().find(|l| l.name == i.link).expect("its own link");
        let Some(lan) = lans.iter().find(|l| Some(&l.name) == i.lan.as_ref()) else { continue };
        if link.external {
            continue;
        }
        let mut others = lan.places.iter().flat_map(|p| &t.links[p.link].members);
        ospf.push(frr::OspfInterface {
            name: &i.name,
            link: &link.name,
            v4: i.address(Family::V4).is_some(),
            v6: i.address(Family::V6).is_some(),
            point_to_point: link.kind == LinkKind::Cable && lan.vlan.is_none(),
            passive: !others.any(|m| m.node != name && speaks_ospf(&m.node)),
        });
    }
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

    const VLANS: &str = include_str!("../../examples/vlans.toml");

    #[test]
    fn a_subnet_holds_for_all_of_a_vlan() {
        let p = ok(VLANS);
        assert_eq!(p.diagnostics, []);
        assert_eq!(addrs(&p, "staff1"), ["10.90.10.2/24", "2001:db8:910::2/64"]);
        assert_eq!(addrs(&p, "staff2"), ["10.90.10.3/24", "2001:db8:910::3/64"]);
        assert_eq!(routes(&p, "guest2"), ["default via 10.90.20.1", "default via 2001:db8:920::1"]);
        // The name of someone in another VLAN is there all the same.
        assert_eq!(p.names("staff1").iter().filter(|(n, _)| *n == "guest2").count(), 2);
        assert!(p.names("sw1").is_empty() && !p.names("r1").iter().any(|(n, _)| *n == "sw1"));
    }

    #[test]
    fn a_router_has_a_leg_in_each_vlan_of_a_trunk() {
        let p = ok(VLANS);
        let r1 = p.node("r1").unwrap();
        let legs: Vec<_> =
            r1.interfaces.iter().map(|i| (i.name.as_str(), i.tag, i.addresses.len())).collect();
        assert_eq!(legs, [("eth0", None, 0), ("eth0.10", Some(10), 2), ("eth0.20", Some(20), 2)]);
        assert_eq!(r1.interface_on("r1-sw1").unwrap().name, "eth0");
        assert!(r1.interfaces[0].lan.is_none(), "nothing is said without a tag there");
    }

    #[test]
    fn a_switch_has_ports_and_no_addresses() {
        let p = ok(VLANS);
        let sw1 = p.node("sw1").unwrap();
        let ports: Vec<_> = sw1.interfaces.iter().map(|i| i.port.as_ref().unwrap().to_string()).collect();
        assert_eq!(ports, ["trunk 10, 20", "trunk 10, 20", "trunk 10, 20", "VLAN 10", "VLAN 20"]);
        assert!(sw1.interfaces.iter().all(|i| i.addresses.is_empty() && i.lan.is_none()));
        assert!(sw1.routes.is_empty());
        assert_eq!(sw1.priority, Some(4096));
        assert!(p.networks.iter().all(|n| n.subnets.is_empty() && n.port.is_some()));
    }

    #[test]
    fn a_native_vlan_is_the_interface_itself() {
        let p = ok("name='t'\n[nodes]\nr={kind='router'}\ns={kind='switch'}\na={}\n\
                    [[links]]\nvlan=99\nvlans=[10]\nsubnet='10.0.99.0/24'\nmembers={r='10.0.10.9',s=[]}\n\
                    [[links]]\nvlan=10\nsubnet='10.0.10.0/24'\nmembers=['a','s']");
        assert_eq!(addrs(&p, "r"), ["10.0.99.1/24", "10.0.10.9/24"]);
        assert_eq!(p.networks[0].port.as_ref().unwrap().to_string(), "trunk 10, native 99");
    }

    #[test]
    fn routers_on_a_switch_are_neighbours_and_not_point_to_point() {
        let p = ok("name='t'\n[nodes]\na={kind='router',routing='ospf'}\nb={kind='router',routing='ospf'}\n\
                    s={kind='switch'}\n\
                    [[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','s']\n[[links]]\nmembers=['s','b']");
        let config = &p.node("b").unwrap().files["/etc/frr/frr.conf"];
        assert!(!config.contains("point-to-point") && !config.contains("passive"), "{config}");
    }

    #[test]
    fn a_router_hands_out_what_is_planned_on_each_of_its_legs() {
        let text = VLANS
            .replace("staff1 = {}", "staff1 = { dhcp = \"client\" }")
            .replace("guest2 = {}", "guest2 = { dhcp = \"client\", ip = \"ipv6\" }")
            .replace("r1 = { kind = \"router\" }", "r1 = { kind = \"router\", dhcp = \"server\" }");
        let p = ok(&text);
        assert_eq!(p.diagnostics, []);
        let config = &p.node("r1").unwrap().files[dnsmasq::CONFIG];
        assert!(config.contains("interface=eth0.10\n") && config.contains("interface=eth0.20\n"), "{config}");
        assert!(config.contains("dhcp-host=staff1,10.90.10.2,[2001:db8:910::2]\n"), "{config}");
        assert!(config.contains("dhcp-host=guest2,[2001:db8:920::3]\n"), "{config}");
        assert_eq!(addrs(&p, "staff1").len(), 2, "where it will be is known");
        assert!(routes(&p, "staff1").is_empty(), "and its way out is not ours to set");

        let alone = ok(&text.replace(", dhcp = \"server\"", ""));
        assert!(messages(&alone).contains("staff1 asks for an address"), "{}", messages(&alone));
        for (from, to, want) in [
            ("guest1 = {}", "guest1 = { dhcp = \"server\" }", "only a router"),
            ("priority = 4096", "dhcp = \"client\"", "a switch does not ask"),
            ("staff1 = {", "staff1 = { gateway = \"10.90.10.9\",", "is told its routes"),
        ] {
            let p = plan_of(&text.replace(from, to));
            assert!(messages(&p).contains(want), "{}", messages(&p));
        }
    }

    #[test]
    fn what_a_node_is_like_does_not_depend_on_its_vlans_name() {
        let json = |p: &Plan| serde_json::to_string(p.node("pc1").unwrap()).unwrap();
        let text = json(&ok(DEMO));
        assert!(!text.contains("lan") && !text.contains("tag") && !text.contains("port"), "{text}");
    }

    #[test]
    fn mistakes_with_switches_are_named() {
        let nodes = "a={}\nb={}\nr={kind='router'}\ns={kind='switch'}";
        let a = "[[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','s']";
        let cases = [
            ("[[links]]\nmembers=['a','s']".into(), "VLAN 1 on a-s: needs a subnet"),
            (format!("{a}\n[[links]]\nsubnet='10.1.0.0/24'\nmembers=['b','s']"), "joined by a switch"),
            (format!("{a}\n[[links]]\nvlan=5\nsubnet='10.0.0.0/25'\nmembers=['b','s']"), "overlaps"),
            (format!("{a}\n[[links]]\nvlan=0\nmembers=['b','s']"), "from 1 to 4094"),
            (format!("{a}\n[[links]]\nvlan=5\nvlans=[5]\nmembers=['b','s']"), "there twice"),
            (
                "[[links]]\nvlan=5\nsubnet='10.0.0.0/24'\nmembers=['a','b']".into(),
                "only a link with a switch",
            ),
            (format!("{a}\n[[links]]\nvlans=[5]\nmembers=['r','s']"), "r is in it"),
            (
                format!("{a}\n[[links]]\nvlans=[5]\nsubnet='10.5.0.0/24'\nmembers=['r','s']"),
                "a trunk carries",
            ),
            ("[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='auto',s='10.0.0.9'}".into(), "is a switch"),
            (format!("{a}\n[[links]]\nname='x'\nexternal=true\nmembers=['s']"), "put a router"),
            (
                "[[links]]\nsubnet='10.0.0.0/24'\nmembers={a='10.0.0.5',s=[]}\n\
                 [[links]]\nmembers={b='10.0.0.5',s=[]}"
                    .into(),
                "used twice",
            ),
        ];
        for (links, want) in cases {
            let p = plan_of(&format!("name='t'\n[nodes]\n{nodes}\n{links}"));
            assert!(!p.is_ok() && messages(&p).contains(want), "{want:?} missing from:\n{}", messages(&p));
        }
        for (node, want) in [
            ("s={kind='switch',priority=5}", "multiple of 4096"),
            ("a={priority=4096}", "only a switch"),
            ("s={kind='switch',gateway='10.0.0.1'}", "no routes"),
        ] {
            let p = plan_of(&format!("name='t'\n[nodes]\n{node}"));
            assert!(messages(&p).contains(want), "{want:?} missing from:\n{}", messages(&p));
        }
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

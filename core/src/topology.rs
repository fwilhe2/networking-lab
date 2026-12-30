// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The topology as a person writes it.
//!
//! Reading one checks its *shape* and fails with a [`ParseError`]. Whether the network makes
//! sense is a separate question, answered with diagnostics by [`crate::plan`], because a
//! half-drawn network must still open.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use indexmap::IndexMap;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};

/// An IP version. A link, a node and a route each belong to one or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Family {
    #[serde(rename = "ipv4")]
    V4,
    #[serde(rename = "ipv6")]
    V6,
}

impl Family {
    pub const ALL: [Family; 2] = [Family::V4, Family::V6];

    pub fn of(addr: IpAddr) -> Family {
        if addr.is_ipv4() { Family::V4 } else { Family::V6 }
    }

    pub fn of_net(net: IpNet) -> Family {
        Family::of(net.addr())
    }

    /// The network that contains every address of this family: a default route's destination.
    pub fn everything(self) -> IpNet {
        match self {
            Family::V4 => "0.0.0.0/0".parse().expect("constant"),
            Family::V6 => "::/0".parse().expect("constant"),
        }
    }
}

impl fmt::Display for Family {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Family::V4 => "IPv4",
            Family::V6 => "IPv6",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Host,
    Router,
    /// A host that runs something worth reaching.
    Server,
    /// Passes frames on by MAC address, within a VLAN. It has no address of its own.
    Switch,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Host, Kind::Router, Kind::Server, Kind::Switch];

    pub fn id(self) -> &'static str {
        match self {
            Kind::Host => "host",
            Kind::Router => "router",
            Kind::Server => "server",
            Kind::Switch => "switch",
        }
    }

    /// Its name on a button or in a list.
    pub fn title(self) -> &'static str {
        match self {
            Kind::Host => "Host",
            Kind::Router => "Router",
            Kind::Server => "Server",
            Kind::Switch => "Switch",
        }
    }
}

/// How a router learns routes it is not directly connected to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Routing {
    /// Only the routes written in the topology.
    #[default]
    Static,
    /// OSPFv2 for IPv4 and OSPFv3 for IPv6, by FRR.
    Ospf,
}

/// A node's part in handing out addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dhcp {
    /// Asks for its addresses.
    Client,
    /// Gives them out, on every subnet it has clients on.
    Server,
}

/// Cable and segment stay separate although engines draw both as a network: a backend that
/// owns its wiring will build a veth pair for one and a bridge for the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    /// Point to point, exactly two ends.
    Cable,
    /// Any number of members that all hear each other, as on a switch without settings.
    Segment,
}

/// A static route, written as `ip route` writes it: `10.0.3.0/24 via 10.0.2.2`.
///
/// The two sides may differ in family: `10.0.3.0/24 via 2001:db8::2` carries IPv4 across a
/// link that has only IPv6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Route {
    pub dest: IpNet,
    pub via: IpAddr,
}

impl Route {
    pub fn default_via(via: IpAddr) -> Route {
        Route { dest: Family::of(via).everything(), via }
    }

    pub fn family(&self) -> Family {
        Family::of_net(self.dest)
    }

    pub fn is_default(&self) -> bool {
        self.dest.prefix_len() == 0
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.is_default() && self.family() == Family::of(self.via) {
            write!(f, "default via {}", self.via)
        } else {
            write!(f, "{} via {}", self.dest, self.via)
        }
    }
}

impl FromStr for Route {
    type Err = String;
    fn from_str(text: &str) -> Result<Route, String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let [dest, "via", via] = words[..] else {
            return Err(format!("route \"{text}\" should look like \"10.0.3.0/24 via 10.0.2.2\""));
        };
        let via: IpAddr = via.parse().map_err(|_| format!("route \"{text}\": {via} is not an address"))?;
        match dest {
            "default" => Ok(Route::default_via(via)),
            _ => Ok(Route { dest: subnet(dest).map_err(|e| format!("route \"{text}\": {e}"))?, via }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    /// Overrides the image for this node's kind.
    pub image: Option<String>,
    /// The IP versions this node speaks. A node takes part in a link's subnet only for these.
    pub families: Vec<Family>,
    pub routing: Routing,
    /// Default gateways written by hand, at most one per family. Otherwise one is found.
    pub gateways: Vec<IpAddr>,
    pub routes: Vec<Route>,
    /// Files to place in the node, by absolute path. They win over generated ones.
    pub files: IndexMap<String, String>,
    /// A switch's priority in the spanning tree. The lowest becomes the root.
    pub priority: Option<u16>,
    pub dhcp: Option<Dhcp>,
    /// Commands for its shell, once it has its addresses and routes.
    pub run: Vec<String>,
}

impl Node {
    pub fn speaks(&self, family: Family) -> bool {
        self.families.contains(&family)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub node: String,
    /// Addresses written by hand. A family with none here gets one allocated.
    pub addresses: Vec<IpAddr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    pub kind: LinkKind,
    pub subnets: Vec<IpNet>,
    /// Connected to the world outside the lab.
    pub external: bool,
    pub members: Vec<Member>,
    /// The VLAN of frames without a tag. Beside `vlans` it is the trunk's native VLAN.
    pub vlan: Option<u16>,
    /// The VLANs whose frames carry a tag, which makes this a trunk.
    pub vlans: Vec<u16>,
}

/// Where frames belong on a switch that was told nothing.
pub const DEFAULT_VLAN: u16 = 1;

impl Link {
    /// The VLAN of frames without a tag, once a switch is on this link. A trunk that names no
    /// native VLAN carries none.
    pub fn untagged(&self) -> Option<u16> {
        self.vlan.or(self.vlans.is_empty().then_some(DEFAULT_VLAN))
    }

    pub fn subnet(&self, family: Family) -> Option<IpNet> {
        self.subnets.iter().copied().find(|s| Family::of_net(*s) == family)
    }

    pub fn has(&self, node: &str) -> bool {
        self.members.iter().any(|m| m.node == node)
    }
}

/// Where a node is drawn. Nothing but a canvas reads it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Topology {
    pub name: String,
    /// Images per node kind, where they differ from the project's own.
    pub images: IndexMap<Kind, String>,
    pub nodes: IndexMap<String, Node>,
    pub links: Vec<Link>,
    pub layout: IndexMap<String, Position>,
}

/// The text is not a topology at all, as opposed to one with problems.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(pub String);

/// Names become container, network and host names, so they follow the strictest of those.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && text.len() <= 31
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl FromStr for Topology {
    type Err = ParseError;
    fn from_str(text: &str) -> Result<Topology, ParseError> {
        let raw: raw::Topology = toml_edit::de::from_str(text)
            .map_err(|e| ParseError(format!("not a topology in TOML: {}", e.to_string().trim_end())))?;
        raw.read().map_err(ParseError)
    }
}

/// Parses a subnet, refusing one with host bits set: `10.0.0.1/24` is an address, and guessing
/// which was meant hides a typo.
pub fn subnet(text: &str) -> Result<IpNet, String> {
    let net: IpNet =
        text.parse().map_err(|_| format!("{text} is not a subnet like 10.0.1.0/24 or 2001:db8:1::/64"))?;
    if net.trunc() != net {
        return Err(format!("{text} has host bits set; the subnet is {}", net.trunc()));
    }
    Ok(net)
}

/// The file as TOML spells it, before its strings are read as addresses.
mod raw {
    use super::*;

    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected one value or a list")]
    enum OneOrMany<T> {
        One(T),
        Many(Vec<T>),
    }

    impl<T> Default for OneOrMany<T> {
        fn default() -> Self {
            OneOrMany::Many(Vec::new())
        }
    }

    impl<T> OneOrMany<T> {
        fn into_vec(self) -> Vec<T> {
            match self {
                OneOrMany::One(x) => vec![x],
                OneOrMany::Many(xs) => xs,
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a list of nodes, or a table of nodes and addresses")]
    enum Members {
        List(Vec<String>),
        Table(IndexMap<String, OneOrMany<String>>),
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Topology {
        name: String,
        #[serde(default)]
        images: IndexMap<Kind, String>,
        #[serde(default)]
        nodes: IndexMap<String, Node>,
        #[serde(default)]
        links: Vec<Link>,
        #[serde(default)]
        layout: IndexMap<String, Position>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Node {
        #[serde(default)]
        kind: Kind,
        image: Option<String>,
        ip: Option<OneOrMany<Family>>,
        #[serde(default)]
        routing: Routing,
        #[serde(default)]
        gateway: OneOrMany<String>,
        #[serde(default)]
        routes: Vec<String>,
        #[serde(default)]
        files: IndexMap<String, String>,
        priority: Option<u16>,
        dhcp: Option<Dhcp>,
        #[serde(default)]
        run: OneOrMany<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Link {
        name: Option<String>,
        kind: Option<LinkKind>,
        #[serde(default)]
        subnet: OneOrMany<String>,
        #[serde(default)]
        external: bool,
        members: Option<Members>,
        vlan: Option<u16>,
        #[serde(default)]
        vlans: OneOrMany<u16>,
    }

    fn address(text: &str) -> Result<IpAddr, String> {
        text.parse().map_err(|_| format!("{text} is not an IP address"))
    }

    impl Topology {
        pub fn read(self) -> Result<super::Topology, String> {
            if !is_name(&self.name) {
                return Err(format!(
                    "name \"{}\": use lowercase letters, digits and '-', like \"demo\"",
                    self.name
                ));
            }
            let mut nodes = IndexMap::new();
            for (name, node) in self.nodes {
                let node = node.read().map_err(|e| format!("node {name}: {e}"))?;
                nodes.insert(name, node);
            }
            let mut links = Vec::new();
            for (i, link) in self.links.into_iter().enumerate() {
                let label = link.name.clone().unwrap_or_else(|| (i + 1).to_string());
                links.push(link.read(i).map_err(|e| format!("link {label}: {e}"))?);
            }
            Ok(super::Topology { name: self.name, images: self.images, nodes, links, layout: self.layout })
        }
    }

    impl Node {
        fn read(self) -> Result<super::Node, String> {
            let mut families = self.ip.map_or_else(|| Family::ALL.to_vec(), OneOrMany::into_vec);
            families.sort();
            families.dedup();
            Ok(super::Node {
                kind: self.kind,
                image: self.image,
                families,
                routing: self.routing,
                gateways: self.gateway.into_vec().iter().map(|a| address(a)).collect::<Result<_, _>>()?,
                routes: self.routes.iter().map(|r| r.parse()).collect::<Result<_, _>>()?,
                files: self.files,
                priority: self.priority,
                dhcp: self.dhcp,
                run: self.run.into_vec(),
            })
        }
    }

    impl Link {
        fn read(self, index: usize) -> Result<super::Link, String> {
            let members: Vec<Member> = match self.members {
                None => Vec::new(),
                Some(Members::List(names)) => {
                    names.into_iter().map(|node| Member { node, addresses: Vec::new() }).collect()
                }
                Some(Members::Table(table)) => table
                    .into_iter()
                    .map(|(node, addrs)| {
                        let written = addrs.into_vec();
                        let addresses = written
                            .iter()
                            .filter(|a| *a != "auto")
                            .map(|a| address(a))
                            .collect::<Result<_, _>>()?;
                        Ok(Member { node, addresses })
                    })
                    .collect::<Result<_, String>>()?,
            };
            let two = members.len() == 2;
            let kind = self.kind.unwrap_or(if two { LinkKind::Cable } else { LinkKind::Segment });
            let name = self.name.unwrap_or_else(|| match kind {
                LinkKind::Cable if two => format!("{}-{}", members[0].node, members[1].node),
                _ => format!("lan{}", index + 1),
            });
            Ok(super::Link {
                name,
                kind,
                subnets: self.subnet.into_vec().iter().map(|s| subnet(s)).collect::<Result<_, _>>()?,
                external: self.external,
                members,
                vlan: self.vlan,
                vlans: self.vlans.into_vec(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Topology {
        text.parse().unwrap()
    }

    fn error(text: &str) -> String {
        text.parse::<Topology>().unwrap_err().to_string()
    }

    #[test]
    fn the_demo_reads_in_the_order_it_is_written() {
        let t = parse(include_str!("../../examples/demo.toml"));
        assert_eq!(t.name, "demo");
        assert_eq!(t.nodes.keys().collect::<Vec<_>>(), ["pc1", "r1", "pc2"]);
        assert_eq!(t.nodes["r1"].kind, Kind::Router);
        assert_eq!(t.links[0].name, "pc1-r1");
        assert_eq!(t.links[0].kind, LinkKind::Cable);
        assert_eq!(t.links[0].subnet(Family::V6), Some("2001:db8:1::/64".parse().unwrap()));
    }

    #[test]
    fn a_node_speaks_both_versions_unless_told_otherwise() {
        let t = parse("name='t'\n[nodes]\na={}\nb={ip='ipv6'}\nc={ip=['ipv4','ipv6']}");
        assert_eq!(t.nodes["a"].families, Family::ALL);
        assert_eq!(t.nodes["b"].families, [Family::V6]);
        assert_eq!(t.nodes["c"].families, Family::ALL);
    }

    #[test]
    fn a_subnet_is_one_or_a_list_and_a_link_may_have_none() {
        let t = parse(
            "name='t'\n[nodes]\na={}\nb={}\n\
             [[links]]\nsubnet='10.0.0.0/24'\nmembers=['a','b']\n[[links]]\nmembers=['a','b']\nname='x'",
        );
        assert_eq!(t.links[0].subnets, ["10.0.0.0/24".parse().unwrap()]);
        assert!(t.links[1].subnets.is_empty());
    }

    #[test]
    fn members_may_name_their_addresses() {
        let t = parse(
            "name='t'\n[nodes]\na={}\nb={}\nc={}\n[[links]]\nname='lan'\nsubnet='10.0.0.0/24'\n\
             members={a='auto', b='10.0.0.5', c=['10.0.0.6','2001:db8::6']}",
        );
        let addrs: Vec<_> = t.links[0].members.iter().map(|m| m.addresses.len()).collect();
        assert_eq!(addrs, [0, 1, 2]);
        assert_eq!(t.links[0].kind, LinkKind::Segment);
    }

    #[test]
    fn routes_read_and_print_like_ip_route() {
        for text in ["10.0.3.0/24 via 10.0.2.2", "default via 10.0.0.1", "default via 2001:db8::1"] {
            assert_eq!(text.parse::<Route>().unwrap().to_string(), text);
        }
        // IPv4 carried by an IPv6 next hop. "default" would be ambiguous here, so it is spelled out.
        let r: Route = "0.0.0.0/0 via 2001:db8::1".parse().unwrap();
        assert_eq!(r.family(), Family::V4);
        assert_eq!(r.to_string(), "0.0.0.0/0 via 2001:db8::1");
        assert!("10.0.3.0/24 10.0.2.2".parse::<Route>().is_err());
        assert!("10.0.3.7/24 via 10.0.2.2".parse::<Route>().unwrap_err().contains("10.0.3.0/24"));
    }

    #[test]
    fn everything_else_a_file_can_say() {
        let t = parse(
            "name='t'\n[images]\nrouter='mine:1'\n[nodes]\nh={image='x', gateway=['10.0.0.1','2001:db8::1']}\n\
             [nodes.r]\nkind='router'\nrouting='ospf'\nroutes=['10.1.0.0/16 via 10.0.0.9']\n\
             dhcp='server'\nrun=['ip link add x type dummy']\n[nodes.r.files]\n'/etc/motd'='hi'\n[[links]]\nname='up'\nexternal=true\nmembers=['r']\n\
             [layout]\nr={x=10,y=20.5}",
        );
        assert_eq!(t.images[&Kind::Router], "mine:1");
        assert_eq!(t.nodes["h"].gateways.len(), 2);
        assert_eq!(t.nodes["r"].routing, Routing::Ospf);
        assert_eq!(t.nodes["r"].files["/etc/motd"], "hi");
        assert_eq!((t.nodes["r"].dhcp, t.nodes["r"].run.len()), (Some(Dhcp::Server), 1));
        assert!(t.links[0].external);
        assert_eq!(t.layout["r"], Position { x: 10.0, y: 20.5 });
    }

    #[test]
    fn a_cable_to_a_switch_is_in_a_vlan_or_carries_several() {
        let t = parse(
            "name='t'\n[nodes]\na={}\ns={kind='switch',priority=4096}\nr={kind='router'}\n\
             [[links]]\nvlan=10\nmembers=['a','s']\n[[links]]\nvlans=[10,20]\nmembers=['s','r']\n\
             [[links]]\nname='x'\nvlans=[10,20]\nvlan=99\nmembers=['s','r']\n\
             [[links]]\nname='y'\nmembers=['s','r']",
        );
        assert_eq!((t.nodes["s"].kind, t.nodes["s"].priority), (Kind::Switch, Some(4096)));
        let untagged: Vec<_> = t.links.iter().map(|l| l.untagged()).collect();
        assert_eq!(untagged, [Some(10), None, Some(99), Some(DEFAULT_VLAN)]);
        assert_eq!(t.links[1].vlans, [10, 20]);
    }

    #[test]
    fn errors_say_what_and_where() {
        assert!(error("name = ").contains("TOML"));
        assert!(error("name = 'Bad Name'").contains("lowercase"));
        assert!(error("name='t'\n[nodes]\na={kind='toaster'}").contains("toaster"));
        assert!(error("name='t'\n[nodes]\na={kid='host'}").contains("kid"));
        assert!(error("name='t'\n[[links]]\nsubnet='10.0.0.1/24'").contains("10.0.0.0/24"));
        assert!(error("name='t'\n[nodes]\na={routes=['nonsense']}").contains("nonsense"));
    }
}

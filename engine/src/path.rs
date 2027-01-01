// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which way packets go between two nodes, and why they stop where they do.
//!
//! `traceroute` shows the way. Where it falls silent it says nothing about the reason, so the
//! nodes are asked for theirs, from the last one that answered on: which way each would send the
//! packet, and whether it knows a way back.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;

use networking_lab_core::{Family, Kind, Plan, PlanInterface, PlanNode};
use serde::Serialize;
use serde_json::Value;

use crate::engine::{EngineError, Output};

/// One stop on the way.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hop {
    /// None if nothing answered, or something that is not in the lab. A switch never answers: it
    /// is here because the packet passed it, and has no address.
    pub node: Option<String>,
    /// The link it was reached over, where that is known.
    pub link: Option<String>,
    pub address: Option<IpAddr>,
    /// There and back.
    pub ms: Option<f64>,
}

/// The way from one node to another over one IP version.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Path {
    pub from: String,
    pub to: String,
    pub family: Family,
    pub address: IpAddr,
    /// Without the node it starts from.
    pub hops: Vec<Hop>,
    pub reached: bool,
    /// Why it was not reached, as a sentence.
    pub reason: Option<String>,
}

impl Path {
    /// The nodes on the way, the first one included.
    pub fn nodes(&self) -> Vec<&str> {
        let hops = self.hops.iter().filter_map(|h| h.node.as_deref());
        std::iter::once(self.from.as_str()).chain(hops).collect()
    }
}

/// Runs a command in a node: its name, and the words of the command.
pub(crate) type Ask<'a> = dyn Fn(&str, &[&str]) -> Result<Output, EngineError> + Sync + 'a;

/// What a switch does with a port right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PortState {
    /// `forwarding`, `blocking` and so on, as the spanning tree protocol calls them.
    state: String,
    vlans: HashSet<u16>,
    /// The VLAN of frames without a tag.
    untagged: Option<u16>,
}

/// By switch and port.
pub(crate) type Ports = HashMap<(String, String), PortState>;

/// Asks every switch. One that does not answer has no ports.
pub(crate) fn ports(plan: &Plan, ask: &Ask) -> Ports {
    let mut out = Ports::new();
    for switch in plan.nodes.iter().filter(|n| n.kind == Kind::Switch) {
        let Ok(said) = ask(&switch.name, &["sh", "-c", "bridge -j link; bridge -j vlan"]) else { continue };
        let answers = serde_json::Deserializer::from_str(&said.stdout).into_iter::<Vec<Value>>();
        for port in answers.map_while(|a| a.ok()).flatten() {
            let Some(name) = port["ifname"].as_str() else { continue };
            let entry = out.entry((switch.name.clone(), name.to_string())).or_default();
            if let Some(state) = port["state"].as_str() {
                entry.state = state.to_string();
            }
            for v in port["vlans"].as_array().into_iter().flatten() {
                let first = v["vlan"].as_u64().unwrap_or(0) as u16;
                if v["flags"].as_array().is_some_and(|f| f.iter().any(|f| f == "PVID")) {
                    entry.untagged = Some(first);
                }
                entry.vlans.extend(first..=v["vlanEnd"].as_u64().map_or(first, |v| v as u16));
            }
        }
    }
    out
}

/// What is wrong when the switches at the ends of a cable disagree on whether a VLAN has a tag.
fn differs(plan: &Plan, ports: &Ports, vlan: u16, switch: &PlanNode, port: &PlanInterface) -> Option<String> {
    let bare = |s: &PlanNode, i: &PlanInterface| {
        ports.get(&(s.name.clone(), i.name.clone())).map(|p| p.untagged == Some(vlan))
    };
    let mine = bare(switch, port)?;
    let others = plan.nodes.iter().filter(|n| n.kind == Kind::Switch && n.name != switch.name);
    let other = others
        .filter_map(|o| Some((o, o.interface_on(&port.link)?)))
        .find(|(o, i)| bare(o, i).is_some_and(|theirs| theirs != mine))?
        .0;
    let (with, without) = if mine { (other, switch) } else { (switch, other) };
    Some(format!("on {}, VLAN {vlan} has a tag for {} and none for {}", port.link, with.name, without.name))
}

/// The switches between two nodes that hear each other, each with the link to it, and then the
/// link to the other node. Or what is in the way, as a sentence.
fn through(
    plan: &Plan,
    ports: &Ports,
    from: &PlanInterface,
    to: &PlanInterface,
) -> Result<(Vec<(String, String)>, String), String> {
    let carried = |i: &PlanInterface| {
        let net = plan.networks.iter().find(|n| n.name == i.link);
        i.tag.or(net.and_then(|n| n.port.as_ref()?.untagged))
    };
    let mut trouble = Vec::new();
    let mut disagree = None;
    let mut seen = HashSet::from([from.link.as_str()]);
    let mut queue = VecDeque::from([(from.link.as_str(), Vec::new())]);
    while let Some((link, way)) = queue.pop_front() {
        if link == to.link {
            return Ok((way, link.to_string()));
        }
        // One link has no VLAN when there is no switch, and then there is no other way.
        let Some(vlan) = carried(from) else { break };
        let mut open = |switch: &PlanNode, port: &PlanInterface| {
            let planned =
                port.port.as_ref().is_some_and(|p| p.untagged == Some(vlan) || p.tagged.contains(&vlan));
            let (s, p) = (&switch.name, &port.name);
            match ports.get(&(s.clone(), p.clone())) {
                Some(now) if now.state == "forwarding" && now.vlans.contains(&vlan) => return true,
                _ if !planned => {}
                None => trouble.push((0, format!("{s} is not running"))),
                Some(now) if now.state == "forwarding" => {
                    trouble.push((
                        1,
                        format!("{s} does not carry VLAN {vlan} on {p}, the port to {}", port.link),
                    ));
                }
                // Meant to be closed, so anything else is a better reason.
                Some(now) if now.state == "blocking" => {
                    trouble.push((3, format!("{s} keeps {p} closed, the port to {}", port.link)));
                }
                Some(now) if now.state == "disabled" => {
                    trouble.push((2, format!("{s} is unplugged from {}", port.link)));
                }
                Some(now) => trouble.push((2, format!("{p} of {s} is {}, wait a few seconds", now.state))),
            }
            false
        };
        for switch in plan.nodes.iter().filter(|n| n.kind == Kind::Switch) {
            let Some(port) = switch.interface_on(link).filter(|i| open(switch, i)) else { continue };
            for next in switch.interfaces.iter().filter(|i| i.name != port.name) {
                if !seen.contains(next.link.as_str()) && open(switch, next) {
                    if let Some(other) = differs(plan, ports, vlan, switch, next) {
                        disagree.get_or_insert(other);
                        continue;
                    }
                    seen.insert(&next.link);
                    let step = (link.to_string(), switch.name.clone());
                    queue.push_back((&next.link, [way.clone(), vec![step]].concat()));
                }
            }
        }
    }
    if let Some(disagree) = disagree {
        return Err(disagree);
    }
    let worst = trouble.into_iter().min_by_key(|(order, _)| *order);
    Err(worst.map_or_else(|| format!("no switch joins {} and {}", from.link, to.link), |(_, t)| t))
}

/// Few probes at a time: a Linux router sends one host six ICMP errors in a row and then one a
/// second, so many at once would leave the next question unanswered.
pub(crate) fn trace(
    plan: &Plan,
    from: &PlanNode,
    to: &PlanNode,
    family: Family,
    address: IpAddr,
    ports: &Ports,
    ask: &Ask,
) -> Result<Path, EngineError> {
    let most = (plan.nodes.len() + 2).min(30).to_string();
    let target = address.to_string();
    let out = ask(&from.name, &["traceroute", "-n", "-q1", "-w1", "-N3", "-m", &most, &target])?;
    if out.exit != 0 && !out.stderr.contains("unreachable") {
        return Err(EngineError(format!("cannot look from {}: {}", from.name, out.stderr.trim())));
    }
    let shared = holders(plan, &out.stdout, ask)?;
    let (hops, reached) = read_trace(plan, ports, &from.name, &out.stdout, address, &shared);
    let mut path =
        Path { from: from.name.clone(), to: to.name.clone(), family, address, hops, reached, reason: None };
    if !reached {
        path.reason = Some(reason(plan, ports, &path, from, ask)?);
    }
    Ok(path)
}

/// Who has the addresses in a trace that the plan gives to nobody: the one an address moves to, of
/// several routers that share it, or the far end of a tunnel that was made inside a node.
fn holders(plan: &Plan, text: &str, ask: &Ask) -> Result<HashMap<IpAddr, String>, EngineError> {
    let mut out = HashMap::new();
    let addresses = text.lines().skip(1).filter_map(|l| l.split_whitespace().nth(1)?.parse::<IpAddr>().ok());
    for a in addresses.filter(|a| owner(plan, *a).is_none()) {
        let near = |n: &&PlanNode| n.interfaces.iter().flat_map(|i| &i.addresses).any(|net| net.contains(&a));
        let mut ask_whom: Vec<_> = plan.nodes.iter().filter(near).collect();
        if ask_whom.is_empty() {
            ask_whom.extend(plan.nodes.iter().filter(|n| n.kind == Kind::Router));
        }
        for node in ask_whom {
            let said = ask(&node.name, &["ip", "-j", "address", "show", "to", &a.to_string()])?;
            let said: Value = serde_json::from_str(&said.stdout).unwrap_or_default();
            // Those who stand by have it as well, on an interface that is down.
            let has = |i: &Value| {
                i["addr_info"].as_array().is_some_and(|a| !a.is_empty())
                    && matches!(i["operstate"].as_str(), Some("UP" | "UNKNOWN"))
            };
            if said.as_array().is_some_and(|all| all.iter().any(has)) {
                out.insert(a, node.name.clone());
                break;
            }
        }
    }
    Ok(out)
}

fn read_trace(
    plan: &Plan,
    ports: &Ports,
    from: &str,
    text: &str,
    target: IpAddr,
    shared_addresses: &HashMap<IpAddr, String>,
) -> (Vec<Hop>, bool) {
    let mut hops: Vec<Hop> = Vec::new();
    let mut at = Some(from.to_string());
    let mut reached = false;
    for line in text.lines().skip(1) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let address = words.get(1).and_then(|w| w.parse::<IpAddr>().ok());
        let refused = words.last().is_some_and(|w| w.starts_with('!'));
        let node = address.and_then(|a| {
            owner(plan, a).map(|n| n.name.clone()).or_else(|| shared_addresses.get(&a).cloned())
        });
        if refused && node.as_deref() == Some(from) {
            // Its own kernel gave up. Nothing went anywhere.
            continue;
        }
        let ends = match (&at, &node, address) {
            (Some(a), Some(b), Some(address)) => shared(plan, a, b, address),
            _ => None,
        };
        let way = ends.and_then(|(a, b)| through(plan, ports, a, b).ok());
        let (switches, link) = way.map_or((Vec::new(), None), |(way, link)| (way, Some(link)));
        hops.extend(switches.into_iter().map(|(link, switch)| Hop {
            node: Some(switch),
            link: Some(link),
            address: None,
            ms: None,
        }));
        at.clone_from(&node);
        hops.push(Hop { node, link, address, ms: words.get(2).and_then(|w| w.parse().ok()) });
        reached |= address == Some(target) && !refused;
    }
    while hops.last().is_some_and(|h| h.address.is_none()) {
        hops.pop();
    }
    (hops, reached)
}

fn owner(plan: &Plan, address: IpAddr) -> Option<&PlanNode> {
    plan.nodes.iter().find(|n| n.interfaces.iter().any(|i| i.addresses.iter().any(|a| a.addr() == address)))
}

/// Where two nodes hear each other. A router answers with the address of the side it was reached
/// on, mostly. So of several it is the one with that address, if they share it.
fn shared<'p>(
    plan: &'p Plan,
    a: &str,
    b: &str,
    address: IpAddr,
) -> Option<(&'p PlanInterface, &'p PlanInterface)> {
    let (a, b) = (plan.node(a)?, plan.node(b)?);
    let shared = || b.interfaces.iter().filter_map(|i| Some((a.interface_in(i.lan.as_deref()?)?, i)));
    let exact = shared().find(|(_, i)| i.addresses.iter().any(|n| n.addr() == address));
    exact.or_else(|| shared().next())
}

enum Route {
    None,
    Out {
        interface: String,
        gateway: Option<IpAddr>,
    },
    /// The node could not be asked.
    Silent,
}

fn route(node: &str, to: IpAddr, ask: &Ask) -> Result<Route, EngineError> {
    let out = ask(node, &["ip", "-j", "route", "get", &to.to_string()])?;
    // 2 is what `ip` says when the kernel refuses. The engine's own refusals are others.
    if out.exit == 2 {
        return Ok(Route::None);
    }
    let answer: Value = serde_json::from_str(&out.stdout).unwrap_or_default();
    let Some(interface) = answer[0]["dev"].as_str() else { return Ok(Route::Silent) };
    // `via` is an IPv6 router for an IPv4 packet.
    let gateway = answer[0]["gateway"].as_str().or_else(|| answer[0]["via"]["host"].as_str());
    Ok(Route::Out { interface: interface.into(), gateway: gateway.and_then(|g| g.parse().ok()) })
}

/// Follows the packet from the last node that answered, asking each for its way on and back.
fn reason(
    plan: &Plan,
    ports: &Ports,
    path: &Path,
    from: &PlanNode,
    ask: &Ask,
) -> Result<String, EngineError> {
    let target = path.address;
    let source = from.address(path.family).expect("both speak this IP version");
    let last = path.hops.iter().rev().find_map(|h| h.node.as_deref()).unwrap_or(&from.name);
    let mut at = plan.node(last).expect("only nodes of the plan are named");
    for _ in 0..=plan.nodes.len() {
        let (interface, gateway) = match route(&at.name, target, ask)? {
            Route::None => return Ok(format!("{} has no route to {target}", at.name)),
            Route::Silent => return Ok(format!("{} is not running", at.name)),
            Route::Out { interface, gateway } => (interface, gateway),
        };
        let towards = gateway.unwrap_or(target);
        let own = at.interfaces.iter().find(|i| i.name == interface);
        let Some((own, lan)) = own.and_then(|i| Some((i, i.lan.as_deref()?))) else {
            return Ok(format!("{} sends it out through {interface}, which is not in the topology", at.name));
        };
        let Some(next) = neighbour(plan, at, lan, towards, ask) else {
            return Ok(format!("{} looks for {towards} on {}, and it is not there", at.name, own.link));
        };
        let end = next.interface_in(lan).expect("a neighbour is on the link");
        let out = ask(&next.name, &["ip", "-j", "link", "show", "dev", &end.name])?;
        let state: Value = serde_json::from_str(&out.stdout).unwrap_or_default();
        if out.exit != 0 {
            return Ok(format!("{} is not running", next.name));
        }
        if !is_up(&state[0]) {
            return Ok(format!("{} is unplugged from {}", next.name, end.link));
        }
        if let Err(trouble) = through(plan, ports, own, end) {
            return Ok(trouble);
        }
        if let Route::None = route(&next.name, source, ask)? {
            return Ok(format!("{} has no route back to {source}", next.name));
        }
        if next.name == path.to {
            return Ok(format!("nothing answers after {last}, although there is a route all the way"));
        }
        at = next;
    }
    Ok("the routes lead in a circle".into())
}

/// Whether an interface is switched on, from `ip -j link` or `ip -j addr`.
pub(crate) fn is_up(interface: &Value) -> bool {
    interface["flags"].as_array().is_none_or(|f| f.iter().any(|f| f == "UP"))
}

/// Who has an address in a broadcast domain. Routing protocols use link-local addresses, which the plan does
/// not know, so where more than one node could be meant they are asked.
fn neighbour<'p>(
    plan: &'p Plan,
    me: &PlanNode,
    lan: &str,
    address: IpAddr,
    ask: &Ask,
) -> Option<&'p PlanNode> {
    if let Some(n) = owner(plan, address) {
        return n.interface_in(lan).map(|_| n);
    }
    let local = matches!(address, IpAddr::V6(a) if a.is_unicast_link_local());
    if !local {
        return None;
    }
    let others: Vec<_> =
        plan.nodes.iter().filter(|n| n.name != me.name && n.interface_in(lan).is_some()).collect();
    if let [only] = others[..] {
        return Some(only);
    }
    others.into_iter().find(|n| {
        let end = &n.interface_in(lan).expect("just filtered").name;
        let out = ask(&n.name, &["ip", "-j", "addr", "show", "dev", end]).ok();
        let list: Value = out.and_then(|o| serde_json::from_str(&o.stdout).ok()).unwrap_or_default();
        let addresses = list[0]["addr_info"].as_array().cloned().unwrap_or_default();
        addresses.iter().any(|a| a["local"].as_str().and_then(|a| a.parse().ok()) == Some(address))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_core::plan;
    use std::collections::HashMap;

    /// A square of routers with a host at two corners. r1 to r4 goes through r2 or r3.
    const SQUARE: &str = r#"
        name = "square"
        [nodes]
        pc1 = { kind = "host" }
        r1 = { kind = "router", routing = "ospf" }
        r2 = { kind = "router", routing = "ospf" }
        r3 = { kind = "router", routing = "ospf" }
        srv = { kind = "host" }
        [[links]]
        name = "left"
        subnet = ["10.1.0.0/24", "2001:db8:1::/64"]
        members = ["pc1", "r1"]
        [[links]]
        name = "core"
        kind = "segment"
        subnet = ["10.2.0.0/24", "2001:db8:2::/64"]
        members = ["r1", "r2", "r3"]
        [[links]]
        name = "spare"
        subnet = ["10.3.0.0/24", "2001:db8:3::/64"]
        members = ["r1", "r3"]
        [[links]]
        name = "right"
        subnet = ["10.4.0.0/24", "2001:db8:4::/64"]
        members = ["r3", "srv"]
    "#;

    fn say(exit: i32, stdout: &str, stderr: &str) -> Output {
        Output { exit, stdout: stdout.into(), stderr: stderr.into() }
    }

    /// Answers by node and the first words of the question. What is not listed works.
    fn look(family: Family, trace_says: Output, answers: &[(&str, &str, Output)]) -> Path {
        let p = plan(&SQUARE.parse().unwrap());
        assert!(p.is_ok(), "{:?}", p.diagnostics);
        let answers: HashMap<_, _> = answers.iter().map(|(n, q, o)| ((*n, *q), o.clone())).collect();
        let ask = |node: &str, words: &[&str]| {
            if words[0] == "traceroute" {
                return Ok(trace_says.clone());
            }
            let question = words[1..].join(" ").replace("-j ", "");
            Ok(answers.get(&(node, question.as_str())).cloned().unwrap_or_else(|| match words[2] {
                "link" => say(0, r#"[{"flags":["BROADCAST","UP"]}]"#, ""),
                _ => say(0, r#"[{"dev":"eth0"}]"#, ""),
            }))
        };
        let (from, to) = (p.node("pc1").unwrap(), p.node("srv").unwrap());
        trace(&p, from, to, family, to.address(family).unwrap(), &Ports::new(), &ask).unwrap()
    }

    #[test]
    fn a_shared_address_is_whoever_has_it_now() {
        for (family, a) in [(Family::V4, "10.1.0.254"), (Family::V6, "2001:db8:1::fe")] {
            let trace = format!("traceroute\n 1  {a}  0.1 ms\n 2  *\n");
            let has = |state: &str| {
                let text = format!(r#"[{{}},{{"operstate":"{state}","addr_info":[{{"local":"{a}"}}]}}]"#);
                say(0, &text, "")
            };
            let question = format!("address show to {a}");
            let first = |state| {
                let path = look(family, say(0, &trace, ""), &[("r1", question.as_str(), has(state))]);
                (path.hops[0].node.clone(), path.hops[0].link.clone())
            };
            assert_eq!(first("UP"), (Some("r1".into()), Some("left".into())));
            assert_eq!(first("DOWN"), (None, None), "it only stands by");
            assert_eq!(first("LOWERLAYERDOWN"), (None, None), "its cable is out");
        }
    }

    #[test]
    fn the_far_end_of_a_tunnel_is_found_by_asking_the_routers() {
        for (family, a) in [(Family::V4, "10.77.0.2"), (Family::V6, "2001:db8:77::2")] {
            let trace = format!("traceroute\n 1  {a}  0.1 ms\n 2  *\n");
            let has = format!(r#"[{{"operstate":"UNKNOWN","addr_info":[{{"local":"{a}"}}]}}]"#);
            let question = format!("address show to {a}");
            let path = look(family, say(0, &trace, ""), &[("r3", question.as_str(), say(0, &has, ""))]);
            assert_eq!((path.hops[0].node.as_deref(), &path.hops[0].link), (Some("r3"), &None));
            let path = look(family, say(0, &trace, ""), &[]);
            assert_eq!(path.hops[0].node, None, "nobody in the lab has it");
        }
    }

    fn address(node: &str, link: &str, family: Family) -> String {
        let p = plan(&SQUARE.parse().unwrap());
        p.node(node).unwrap().interface_on(link).unwrap().address(family).unwrap().addr().to_string()
    }

    fn lines(all: &[&str]) -> Output {
        let hops = all.iter().enumerate().map(|(i, l)| format!(" {}  {l}\n", i + 1));
        say(0, &format!("traceroute to x\n{}", hops.collect::<String>()), "")
    }

    #[test]
    fn each_hop_gets_its_node_and_the_link_it_came_over() {
        for family in Family::ALL {
            let a = |n, l| address(n, l, family);
            let out = lines(&[
                &format!("{}  0.175 ms", a("r1", "left")),
                &format!("{}  0.092 ms", a("r3", "spare")),
                &format!("{}  0.091 ms", a("srv", "right")),
            ]);
            let path = look(family, out, &[]);
            assert!(path.reached && path.reason.is_none());
            let seen: Vec<_> =
                path.hops.iter().map(|h| (h.node.as_deref().unwrap(), h.link.as_deref().unwrap())).collect();
            assert_eq!(seen, [("r1", "left"), ("r3", "spare"), ("srv", "right")]);
            assert_eq!(path.hops[2].ms, Some(0.091));
        }
    }

    #[test]
    fn a_router_that_stays_silent_leaves_a_gap_but_not_an_end() {
        let v4 = |n, l| address(n, l, Family::V4);
        let out = lines(&[
            &format!("{}  0.1 ms", v4("r1", "left")),
            "*",
            &format!("{}  0.1 ms", v4("srv", "right")),
        ]);
        let path = look(Family::V4, out, &[]);
        assert!(path.reached);
        assert_eq!(path.hops.len(), 3);
        assert_eq!((&path.hops[1].node, &path.hops[2].link), (&None, &None));
    }

    #[test]
    fn a_host_without_a_way_out_is_named() {
        let to = address("srv", "right", Family::V4);
        let nothing = say(1, "traceroute to x\n", "connect: Network is unreachable\n");
        let none = say(2, "", "RTNETLINK answers: Network is unreachable\n");
        let path = look(Family::V4, nothing, &[("pc1", &format!("route get {to}"), none)]);
        assert!(path.hops.is_empty() && !path.reached);
        assert_eq!(path.reason, Some(format!("pc1 has no route to {to}")));
    }

    #[test]
    fn a_router_that_refuses_is_the_end_and_is_named() {
        let to = address("srv", "right", Family::V6);
        let out = lines(&[&format!("{}  0.080 ms !N", address("r1", "left", Family::V6))]);
        let none = say(2, "", "RTNETLINK answers: Network is unreachable\n");
        let path = look(Family::V6, out, &[("r1", &format!("route get {to}"), none)]);
        assert_eq!(path.hops.len(), 1);
        assert_eq!(path.reason, Some(format!("r1 has no route to {to}")));
    }

    /// The packet arrives and the answer does not, which looks just like a packet lost.
    #[test]
    fn a_missing_way_back_is_told_from_a_missing_way_there() {
        let to = address("srv", "right", Family::V4);
        let back = address("pc1", "left", Family::V4);
        let out = lines(&[&format!("{}  0.1 ms", address("r1", "left", Family::V4)), "*", "*"]);
        let on = format!(r#"[{{"dev":"eth2","gateway":"{}"}}]"#, address("r3", "spare", Family::V4));
        let none = say(2, "", "RTNETLINK answers: Network is unreachable\n");
        let r3 = say(0, r#"[{"dev":"eth2"}]"#, "");
        let path = look(
            Family::V4,
            out,
            &[
                ("r1", &format!("route get {to}"), say(0, &on, "")),
                ("r3", &format!("route get {to}"), r3),
                ("srv", &format!("route get {back}"), none),
            ],
        );
        assert_eq!(path.hops.len(), 1, "silence at the end is not a hop");
        assert_eq!(path.reason, Some(format!("srv has no route back to {back}")));
    }

    /// The wrong netmask: the host asks its own cable for someone far away, and in the end says
    /// itself that nobody answered.
    #[test]
    fn a_host_that_looks_on_the_wrong_link_is_not_a_hop_to_itself() {
        let to = address("srv", "right", Family::V4);
        let out = lines(&[&format!("{}  399.12 ms !H", address("pc1", "left", Family::V4))]);
        let path =
            look(Family::V4, out, &[("pc1", &format!("route get {to}"), say(0, r#"[{"dev":"eth0"}]"#, ""))]);
        assert!(path.hops.is_empty(), "{:?}", path.hops);
        assert_eq!(path.reason, Some(format!("pc1 looks for {to} on left, and it is not there")));
    }

    #[test]
    fn a_link_local_router_on_a_switch_is_found_by_asking() {
        let to = address("srv", "right", Family::V6);
        let out = lines(&[&format!("{}  0.1 ms", address("r1", "left", Family::V6))]);
        let on = say(0, r#"[{"dev":"eth1","gateway":"fe80::3"}]"#, "");
        let r3 = say(0, r#"[{"addr_info":[{"local":"fe80::3"}]}]"#, "");
        let down = say(0, r#"[{"flags":["BROADCAST"]}]"#, "");
        let path = look(
            Family::V6,
            out,
            &[
                ("r1", &format!("route get {to}"), on),
                ("r3", "addr show dev eth0", r3),
                ("r3", "link show dev eth0", down),
            ],
        );
        assert_eq!(path.reason.as_deref(), Some("r3 is unplugged from core"));
    }

    #[test]
    fn a_node_that_cannot_be_asked_is_not_running() {
        let to = address("srv", "right", Family::V4);
        let out = lines(&[&format!("{}  0.1 ms", address("r3", "core", Family::V4))]);
        let on = say(0, r#"[{"dev":"eth2"}]"#, "");
        let gone = say(255, "", "Error: container state improper");
        let path = look(
            Family::V4,
            out,
            &[("r3", &format!("route get {to}"), on), ("srv", "link show dev eth0", gone)],
        );
        assert_eq!(path.reason.as_deref(), Some("srv is not running"));
    }

    /// A firewall, for one. The routes say nothing about it, and neither may we.
    #[test]
    fn silence_without_a_reason_is_said_to_be_that() {
        let to = address("srv", "right", Family::V4);
        let out = lines(&[&format!("{}  0.1 ms", address("r3", "core", Family::V4))]);
        let on = say(0, r#"[{"dev":"eth2"}]"#, "");
        let path = look(Family::V4, out, &[("r3", &format!("route get {to}"), on)]);
        let says = "nothing answers after r3, although there is a route all the way";
        assert_eq!(path.reason.as_deref(), Some(says));
    }

    #[test]
    fn a_circle_ends() {
        let to = address("srv", "right", Family::V4);
        let out = lines(&["*"]);
        let via = |dev: &str, n, l| {
            say(0, &format!(r#"[{{"dev":"{dev}","gateway":"{}"}}]"#, address(n, l, Family::V4)), "")
        };
        let path = look(
            Family::V4,
            out,
            &[
                ("pc1", &format!("route get {to}"), via("eth0", "r1", "left")),
                ("r1", &format!("route get {to}"), via("eth1", "r2", "core")),
                ("r2", &format!("route get {to}"), via("eth0", "r1", "core")),
            ],
        );
        assert_eq!(path.reason.as_deref(), Some("the routes lead in a circle"));
    }

    const VLANS: &str = include_str!("../../examples/vlans.toml");

    /// Two hosts of one VLAN on two switches with two cables, of which one is closed.
    fn switched(
        from: &str,
        to: &str,
        trace_says: Output,
        change: impl Fn(&str, &str) -> Option<&'static str> + Sync,
    ) -> Path {
        let p = plan(&VLANS.parse().unwrap());
        let ask = |node: &str, words: &[&str]| -> Result<Output, EngineError> {
            if words[0] == "traceroute" {
                return Ok(trace_says.clone());
            }
            if words[0] == "sh" {
                let sw = p.node(node).unwrap();
                let state = |i: &PlanInterface| {
                    let usual =
                        if (node, i.link.as_str()) == ("sw2", "uplink2") { "blocking" } else { "forwarding" };
                    let state =
                        change(node, &i.link).filter(|c| !["no vlan", "bare"].contains(c)).unwrap_or(usual);
                    format!(r#"{{"ifname":"{}","state":"{state}"}}"#, i.name)
                };
                let vlans = |i: &PlanInterface| {
                    let port = i.port.as_ref().unwrap();
                    let list = port.untagged.iter().chain(&port.tagged);
                    let list = list.filter(|_| change(node, &i.link) != Some("no vlan"));
                    let bare =
                        |v: u16| port.untagged == Some(v) || v == 10 && change(node, &i.link) == Some("bare");
                    let list = list.map(|v| match bare(*v) {
                        true => format!(r#"{{"vlan":{v},"flags":["PVID","Egress Untagged"]}}"#),
                        false => format!(r#"{{"vlan":{v}}}"#),
                    });
                    let list = list.collect::<Vec<_>>().join(",");
                    format!(r#"{{"ifname":"{}","vlans":[{list}]}}"#, i.name)
                };
                let join = |f: &dyn Fn(&PlanInterface) -> String| {
                    sw.interfaces.iter().map(f).collect::<Vec<_>>().join(",")
                };
                return Ok(say(0, &format!("[{}]\n[{}]", join(&state), join(&vlans)), ""));
            }
            Ok(match words[2] {
                "link" => say(0, r#"[{"flags":["BROADCAST","UP"]}]"#, ""),
                _ => say(0, r#"[{"dev":"eth0"}]"#, ""),
            })
        };
        let (from, to) = (p.node(from).unwrap(), p.node(to).unwrap());
        let address = to.address(Family::V6).unwrap();
        trace(&p, from, to, Family::V6, address, &ports(&p, &ask), &ask).unwrap()
    }

    fn steps(path: &Path) -> Vec<(&str, &str)> {
        path.hops.iter().map(|h| (h.link.as_deref().unwrap(), h.node.as_deref().unwrap())).collect()
    }

    #[test]
    fn the_switches_on_the_way_are_shown_and_the_closed_cable_is_not_taken() {
        let path = switched("staff1", "staff2", lines(&["2001:db8:910::3  0.1 ms"]), |_, _| None);
        assert!(path.reached);
        let want = [("sw1-staff1", "sw1"), ("uplink1", "sw2"), ("sw2-staff2", "staff2")];
        assert_eq!(steps(&path), want);
        // The spanning tree changes when the open one is pulled.
        let path = switched("staff1", "staff2", lines(&["2001:db8:910::3  0.1 ms"]), |_, link| match link {
            "uplink1" => Some("disabled"),
            "uplink2" => Some("forwarding"),
            _ => None,
        });
        assert_eq!(steps(&path)[1], ("uplink2", "sw2"));
    }

    #[test]
    fn between_vlans_the_router_is_passed_and_its_cable_twice() {
        let trace = lines(&["2001:db8:910::1  0.1 ms", "2001:db8:920::2  0.1 ms"]);
        let path = switched("staff1", "guest1", trace, |_, _| None);
        let want = [("sw1-staff1", "sw1"), ("r1-sw1", "r1"), ("r1-sw1", "sw1"), ("sw1-guest1", "guest1")];
        assert_eq!(steps(&path), want);
    }

    #[test]
    fn a_switch_that_does_not_pass_it_on_is_named() {
        let lost = |change: fn(&str, &str) -> Option<&'static str>| {
            let path = switched("staff1", "staff2", lines(&["*"]), change);
            assert!(path.hops.is_empty(), "{:?}", path.hops);
            path.reason.unwrap()
        };
        let no_vlan = lost(|node, link| (node == "sw1" && link == "uplink1").then_some("no vlan"));
        assert_eq!(no_vlan, "sw1 does not carry VLAN 10 on eth1, the port to uplink1");
        let pulled = lost(|_, link| link.starts_with("uplink").then_some("disabled"));
        assert_eq!(pulled, "sw1 is unplugged from uplink1");
        let native = lost(|node, link| (node == "sw1" && link == "uplink1").then_some("bare"));
        assert_eq!(native, "on uplink1, VLAN 10 has a tag for sw2 and none for sw1");
        let young = lost(|_, _| Some("learning"));
        assert_eq!(young, "eth3 of sw1 is learning, wait a few seconds");
    }
}

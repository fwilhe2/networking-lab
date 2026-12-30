// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Plan to engine commands, in the docker command line dialect. Pure: runs nothing.
//!
//! The result is what `render` prints as a script and what `up` runs, so a person can read it,
//! change it and run it without this program.
//!
//! What is known about the engines, all checked on podman 6.2 and docker 29.10:
//!
//! - An engine network keeps one address of each subnet for its own gateway. Docker's *isolated*
//!   gateway mode (28 and later) does without on an internal network. Podman cannot, but it can
//!   make a network with no addressing at all, and then the lab sets addresses itself. That is
//!   done only where the gateway would be in the way.
//! - Podman quietly adds an IPv4 subnet to a network created with only an IPv6 one.
//! - Docker refuses to assign the all-zeros address of an IPv6 subnet, which /127 needs.
//! - An interface that is set down loses its IPv6 addresses and every route through it, and gets
//!   neither back by itself. Its peers see no difference: a bridge is in between.
//! - Docker makes no network without addresses, so one that only carries frames gets an IPv6
//!   subnet nobody uses, and the addresses from it are taken away again.
//! - The engine's bridge passes on frames with a VLAN tag, and those of the spanning tree
//!   protocol. It keeps back what is sent to 01:80:c2:00:00:02 (LACP) and :0e (LLDP).
//! - Podman refuses a subnet that any interface on the host already uses, docker's included.

use std::collections::HashSet;
use std::net::IpAddr;

use ipnet::IpNet;
use networking_lab_core::{
    Dhcp, Diagnostic, Family, Kind, Plan, PlanInterface, PlanNetwork, PlanNode, PlanRoute, Port, Via,
};

pub const LABEL_LAB: &str = "io.github.fwilhe2.networking-lab.lab";
pub const LABEL_NODE: &str = "io.github.fwilhe2.networking-lab.node";
pub const LABEL_KIND: &str = "io.github.fwilhe2.networking-lab.kind";
pub const LABEL_LINK: &str = "io.github.fwilhe2.networking-lab.link";
pub const LABEL_SUBNETS: &str = "io.github.fwilhe2.networking-lab.subnets";
/// A digest of everything the topology said about the node when it was created.
pub const LABEL_DIGEST: &str = "io.github.fwilhe2.networking-lab.digest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Podman,
    Docker,
    /// Never tried on a real nerdctl.
    Nerdctl,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    CreateNetwork(String),
    CreateContainer(String),
    /// Puts something in a container before it starts.
    Prepare(String),
    Start(String),
    /// Sets something that is gone when the container stops.
    Configure(String),
    /// Writes the lab's lines in `/etc/hosts`, which change with any node of the lab.
    Names(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Without the program. In a step with `content`, [`FILE`] stands for a file holding it.
    pub args: Vec<String>,
    pub why: String,
    pub role: Role,
    pub content: Option<String>,
}

pub const FILE: &str = "<file>";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub steps: Vec<Step>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn container_name(lab: &str, node: &str) -> String {
    format!("{lab}-{node}")
}

pub fn network_name(lab: &str, link: &str) -> String {
    format!("{lab}-{link}")
}

/// The top address of a subnet, which leaves .1 and ::1 to routers.
fn gateway(subnet: IpNet) -> IpAddr {
    from_top(subnet, 0)
}

/// Counts down from the highest address an engine will hand out.
fn from_top(subnet: IpNet, n: u32) -> IpAddr {
    match subnet {
        IpNet::V4(s) => IpAddr::V4(u32::from(s.broadcast()).saturating_sub(n + 1).into()),
        IpNet::V6(s) => IpAddr::V6(u128::from(s.broadcast()).saturating_sub(n.into()).into()),
    }
}

/// Who gives the interfaces on a network their addresses.
#[derive(Clone, Copy, PartialEq)]
enum Addressing {
    Engine,
    /// The network only carries frames, and `ip addr` does the rest.
    Lab,
}

struct Renderer<'a> {
    plan: &'a Plan,
    flavor: Flavor,
    out: Artifact,
}

pub fn render(plan: &Plan, flavor: Flavor) -> Artifact {
    let mut r = Renderer { plan, flavor, out: Artifact { steps: Vec::new(), diagnostics: Vec::new() } };
    for net in &plan.networks {
        r.network(net);
    }
    for node in &plan.nodes {
        r.node(node);
    }
    r.out
}

/// Ends the lines of `/etc/hosts` that belong to the lab. All others are left alone.
pub const HOSTS_MARK: &str = "# lab";

/// The lines a node's `/etc/hosts` has for the others.
pub fn host_lines(plan: &Plan, node: &str) -> Vec<String> {
    plan.names(node).iter().map(|(name, address)| format!("{address} {name} {HOSTS_MARK}")).collect()
}

/// An engine's own name server only knows who is on the same network. The file is mounted, so it
/// can be written but not replaced.
///
/// A name server in the node has read the old one, and is told.
fn hosts_command(lines: Vec<String>, name_server: bool) -> Vec<String> {
    let mut script = format!(
        "others=$(grep -v '{HOSTS_MARK}$' /etc/hosts); printf '%s\\n' \"$others\" \"$@\" > /etc/hosts"
    );
    if name_server {
        script += "; pkill -HUP -x dnsmasq || true";
    }
    [strings(&["sh", "-c", &script, "hosts"]), lines].concat()
}

/// FNV-1a. Stable across runs, versions and machines, unlike the standard library's hasher.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

/// The digest a node's container carries when it matches the plan.
pub fn node_digest(node: &PlanNode) -> String {
    format!("{:016x}", hash(&serde_json::to_string(node).expect("a plan is plain data")))
}

/// The same for a node each time it is made. Its neighbours remember it, and would send to the old
/// one for most of a minute. The first byte says that no manufacturer gave it out.
fn mac(lab: &str, node: &str, link: &str) -> String {
    let [.., a, b, c, d, e] = hash(&format!("{lab}/{node}/{link}")).to_be_bytes();
    format!("02:{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}")
}

/// Runs a program that an older image may not have, and says what to do then.
fn daemon_command(program: &str, start: &str) -> Vec<String> {
    let script = format!(
        "command -v {program} > /dev/null || {{ echo 'this image has no {program}; \
         `networking-lab build` makes one that has' >&2; exit 1; }}; {start}"
    );
    strings(&["sh", "-c", &script])
}

/// Hands out addresses, and answers for the names in `/etc/hosts`. What it says goes where the
/// container's own output goes.
fn dhcp_server_command() -> Vec<String> {
    daemon_command("dnsmasq", "dnsmasq --test && { dnsmasq --keep-in-foreground > /proc/1/fd/1 2>&1 & }")
}

/// Asks for addresses until it gets them, and keeps them. It does not wait: whoever hands them
/// out may not be there yet.
fn dhcp_client_command(node: &PlanNode) -> Vec<String> {
    let names: Vec<&str> =
        node.interfaces.iter().filter(|i| !i.addresses.is_empty()).map(|i| i.name.as_str()).collect();
    let speaks = |f| node.interfaces.iter().any(|i| i.address(f).is_some());
    let only = match (speaks(Family::V4), speaks(Family::V6)) {
        (true, false) => " -4",
        (false, true) => " -6",
        _ => "",
    };
    daemon_command("dhcpcd", &format!("dhcpcd -q -b{only} {}", names.join(" ")))
}

/// The setting that lets an interface keep its other addresses when it loses the first.
fn promote(interface: &str) -> String {
    format!("net.ipv4.conf.{interface}.promote_secondaries=1")
}

/// The bridge in a switch, which its ports belong to.
pub const BRIDGE: &str = "br0";

/// A subnet for docker, which insists on one. Private, and another for each link.
fn placeholder(lab: &str, link: &str) -> String {
    let [_, a, b, c, d, e, f, g] = hash(&format!("{lab}/{link}")).to_be_bytes();
    format!("fd{a:02x}:{b:02x}{c:02x}:{d:02x}{e:02x}:{f:02x}{g:02x}::/64")
}

/// Makes a switch. No port is in any VLAN until it is told, and the spanning tree is as quick as
/// its timers allow, which is eight seconds until a port forwards.
fn bridge_command(priority: Option<u16>) -> Vec<String> {
    let mut command = strings(&["ip", "link", "add", BRIDGE, "type", "bridge", "stp_state", "1"]);
    command.extend(strings(&["forward_delay", "400", "hello_time", "100", "max_age", "600"]));
    if let Some(p) = priority {
        command.extend(["priority".into(), p.to_string()]);
    }
    command.extend(strings(&["vlan_filtering", "1", "vlan_default_pvid", "0"]));
    command
}

/// Puts a port into the switch and its VLANs. It is a socket for a cable and speaks no IP.
fn port_command(name: &str, port: &Port) -> Vec<String> {
    let mut script = format!(
        "ip link set {name} addrgenmode none && ip -6 addr flush dev {name} && \
         ip link set {name} master {BRIDGE} up"
    );
    if let Some(v) = port.untagged {
        script += &format!(" && bridge vlan add dev {name} vid {v} pvid untagged");
    }
    for v in &port.tagged {
        script += &format!(" && bridge vlan add dev {name} vid {v}");
    }
    strings(&["sh", "-c", &script])
}

/// The subnets label a network carries when it matches the plan.
pub fn subnets_label(net: &PlanNetwork) -> String {
    net.subnets.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",")
}

/// What sets a planned route, whatever was there before.
fn route_command(plan: &Plan, route: &PlanRoute) -> Vec<String> {
    let family = if route.family() == Family::V4 { "-4" } else { "-6" };
    let dest = if route.dest.prefix_len() == 0 { "default".into() } else { route.dest.to_string() };
    let via = match &route.via {
        Via::Address(a) => *a,
        Via::Outside(link) => {
            let net = plan.networks.iter().find(|n| n.name == *link).expect("a planned link");
            let subnet = net.subnets.iter().find(|s| Family::of_net(**s) == route.family());
            gateway(*subnet.expect("the node has an address there"))
        }
    };
    let mut command = strings(&["ip", family, "route", "replace", &dest, "via"]);
    if route.family() == Family::V4 && via.is_ipv6() {
        command.push("inet6".into());
    }
    command.push(via.to_string());
    command
}

fn address_command(verb: &str, address: IpNet, interface: &str) -> Vec<String> {
    strings(&["ip", "addr", verb, &address.to_string(), "dev", interface])
}

/// Pulls a node's cable out of a link or puts it back. The kernel drops the IPv6 addresses of an
/// interface that goes down and every route through it, so putting it back sets them again.
/// Empty if the node is not on the link.
pub fn plug_steps(plan: &Plan, node: &PlanNode, link: &str, on: bool) -> Vec<Step> {
    let Some(cable) = node.interface_on(link) else { return Vec::new() };
    let c = container_name(&plan.lab, &node.name);
    let state = if on { "up" } else { "down" };
    let mut commands = vec![strings(&["ip", "link", "set", &cable.name, state])];
    if on {
        let all = || node.interfaces.iter().filter(|i| i.link == link);
        for i in all() {
            if i.tag.is_some() {
                commands.push(strings(&["ip", "link", "set", &i.name, "up"]));
            }
            // A client notices by itself, and asks again.
            if node.dhcp != Some(Dhcp::Client) {
                commands.extend(i.addresses.iter().map(|a| address_command("replace", *a, &i.name)));
            }
        }
        let through = |r: &&PlanRoute| match &r.via {
            Via::Address(a) => all().flat_map(|i| &i.addresses).any(|n| n.contains(a)),
            Via::Outside(l) => l == link,
        };
        commands.extend(node.routes.iter().filter(through).map(|r| route_command(plan, r)));
    }
    let why = format!("{}: {} {link}", node.name, if on { "plugged into" } else { "unplugged from" });
    let step = |command| Step {
        args: [strings(&["exec", &c]), command].concat(),
        why: why.clone(),
        role: Role::Configure(c.clone()),
        content: None,
    };
    commands.into_iter().map(step).collect()
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

impl Renderer<'_> {
    fn error(&mut self, message: String) {
        self.out.diagnostics.push(Diagnostic::error(message));
    }

    fn step(&mut self, args: Vec<String>, why: String, role: Role) {
        self.out.steps.push(Step { args, why, role, content: None });
    }

    fn addresses_on<'p>(&self, link: &'p str) -> impl Iterator<Item = IpNet> + use<'_, 'p> {
        self.plan
            .nodes
            .iter()
            .filter_map(move |n| n.interface_on(link))
            .flat_map(|i| i.addresses.iter().copied())
    }

    /// Whether the engine's gateway would take an address the lab needs, or not fit at all. Routers
    /// may share one that the plan gives to nobody, and which it knows only as a next hop.
    fn gateway_in_the_way(&self, net: &PlanNetwork) -> bool {
        let too_small = net.subnets.iter().any(|s| s.max_prefix_len() - s.prefix_len() < 2);
        let hops = self.plan.nodes.iter().flat_map(|n| &n.routes).filter_map(|r| match r.via {
            Via::Address(a) => Some(a),
            Via::Outside(_) => None,
        });
        let mut needed = self.addresses_on(&net.name).map(|a| a.addr()).chain(hops);
        too_small || needed.any(|a| net.subnets.iter().any(|s| gateway(*s) == a))
    }

    fn addressing(&self, net: &PlanNetwork) -> Addressing {
        let v4 = net.subnets.iter().any(|s| Family::of_net(*s) == Family::V4);
        if net.port.is_some() {
            return Addressing::Lab;
        }
        if self.flavor == Flavor::Podman && !net.external && (!v4 || self.gateway_in_the_way(net)) {
            Addressing::Lab
        } else {
            Addressing::Engine
        }
    }

    fn network(&mut self, net: &PlanNetwork) {
        let has = |family| net.subnets.iter().any(|s| Family::of_net(*s) == family);
        let isolated = self.flavor == Flavor::Docker && !net.external;
        let addressing = self.addressing(net);
        let mut args = strings(&["network", "create"]);

        if !isolated && addressing == Addressing::Engine && self.gateway_in_the_way(net) {
            self.error(format!(
                "{}: the engine needs the top address of the subnet for its gateway, and it is taken or \
                 the subnet is too small",
                net.name
            ));
        }
        if net.external && !has(Family::V4) && self.flavor == Flavor::Podman {
            self.error(format!("{}: podman needs an IPv4 subnet on an external link", net.name));
        }
        if self.flavor == Flavor::Docker
            && self
                .addresses_on(&net.name)
                .any(|a| Family::of_net(a) == Family::V6 && a.addr() == a.network())
        {
            self.error(format!(
                "{}: docker cannot assign the first address of an IPv6 subnet, so a /127 does not work; \
                 use a /126, or the usual /64",
                net.name
            ));
        }

        if !net.external {
            args.push("--internal".into());
        }
        if isolated {
            for v in ["ipv4", "ipv6"] {
                args.extend(["-o".into(), format!("com.docker.network.bridge.gateway_mode_{v}=isolated")]);
            }
        }
        if net.port.is_some() && self.flavor == Flavor::Nerdctl {
            self.error(format!(
                "{}: nobody has tried a switch on this engine; use podman or docker",
                net.name
            ));
        }
        if addressing == Addressing::Lab && self.flavor == Flavor::Docker {
            let subnet = placeholder(&self.plan.lab, &net.name);
            args.extend(strings(&["--ipv4=false", "--ipv6", "--subnet", &subnet]));
        } else if addressing == Addressing::Lab {
            args.extend(strings(&["--ipam-driver", "none"]));
        } else {
            if self.flavor == Flavor::Docker && !has(Family::V4) {
                args.push("--ipv4=false".into());
            }
            if has(Family::V6) {
                args.push("--ipv6".into());
            }
            for s in &net.subnets {
                args.extend(["--subnet".into(), s.to_string()]);
                if !isolated {
                    args.extend(["--gateway".into(), gateway(*s).to_string()]);
                }
            }
        }
        let name = network_name(&self.plan.lab, &net.name);
        for (key, value) in [
            (LABEL_LAB, self.plan.lab.clone()),
            (LABEL_LINK, net.name.clone()),
            (LABEL_SUBNETS, subnets_label(net)),
        ] {
            args.extend(["--label".into(), format!("{key}={value}")]);
        }
        args.push(name.clone());
        let what = match &net.port {
            Some(port) => port.to_string(),
            None => subnets_label(net).replace(',', " and "),
        };
        let why = format!("{}: {what}", net.name);
        self.step(args, why, Role::CreateNetwork(name));
    }

    /// An address nobody has, for a family the engine insists on and the node does not speak.
    fn spare(&mut self, net: &PlanNetwork, subnet: IpNet, nth: u32) -> Option<IpAddr> {
        let used: HashSet<IpAddr> = self.addresses_on(&net.name).map(|a| a.addr()).collect();
        let spare = from_top(subnet, nth + 1);
        if used.contains(&spare) || !subnet.contains(&spare) || spare == subnet.network() {
            self.error(format!("{}: {subnet} has no spare address, which this engine needs", net.name));
            return None;
        }
        Some(spare)
    }

    fn node(&mut self, node: &PlanNode) {
        let c = container_name(&self.plan.lab, &node.name);
        let router = node.kind == Kind::Router;
        // --init: a PID 1 that passes on SIGTERM, so stopping does not take ten seconds.
        let mut args = strings(&["create", "--name", &c, "--hostname", &node.name, "--init"]);
        for (key, value) in [
            (LABEL_LAB, self.plan.lab.clone()),
            (LABEL_NODE, node.name.clone()),
            (LABEL_KIND, node.kind.id().to_string()),
            (LABEL_DIGEST, node_digest(node)),
        ] {
            args.extend(["--label".into(), format!("{key}={value}")]);
        }
        // NET_ADMIN sets addresses and routes; NET_RAW is for ping and tcpdump.
        args.extend(strings(&["--cap-add", "NET_ADMIN", "--cap-add", "NET_RAW"]));
        if router {
            // FRR's daemons ask for SYS_ADMIN and exit without it.
            args.extend(strings(&["--cap-add", "SYS_ADMIN"]));
            args.extend(strings(&["--sysctl", "net.ipv4.ip_forward=1"]));
            args.extend(strings(&["--sysctl", "net.ipv6.conf.all.forwarding=1"]));
        }

        // dhcpcd wants this on each interface, and cannot set it: a container may only read it.
        let client = node.dhcp == Some(Dhcp::Client);
        if client {
            args.extend(["--sysctl".into(), promote("default")]);
        }

        let mut configure: Vec<(Vec<String>, String)> = Vec::new();
        if node.kind == Kind::Switch {
            configure
                .push((bridge_command(node.priority), "a switch, with the spanning tree protocol".into()));
        }
        for i in &node.interfaces {
            if let Some(tag) = i.tag {
                let (cable, _) = i.name.rsplit_once('.').expect("called after the interface it is on");
                let add = ["ip", "link", "add", "link", cable, "name", &i.name, "type", "vlan", "id"];
                let add = [strings(&add), vec![tag.to_string()]].concat();
                configure.push((add, format!("a leg in VLAN {tag}")));
                configure.push((strings(&["ip", "link", "set", &i.name, "up"]), format!("{} is on", i.name)));
                configure.extend(
                    i.addresses
                        .iter()
                        .filter(|_| !client)
                        .map(|a| (address_command("replace", *a, &i.name), format!("{} is {a}", i.name))),
                );
                continue;
            }
            let plan = self.plan;
            let net = plan.networks.iter().find(|n| n.name == i.link).expect("links become networks");
            let (addresses, after) = self.interface(node, net, i);
            args.extend(["--network".into(), self.attachment(&node.name, &i.link, &i.name, &addresses)]);
            if client && self.flavor == Flavor::Podman {
                args.extend(["--sysctl".into(), promote(&i.name)]);
            } else if client {
                // Docker takes it only here.
                let option = "driver-opt=com.docker.network.endpoint.sysctls=";
                let to = args.last_mut().expect("just added");
                *to =
                    to.replacen(",mac-address=", &format!(",{option}{},mac-address=", promote("IFNAME")), 1);
            }
            configure.extend(after);
        }
        if node.kind == Kind::Switch {
            let on = format!("ip link set {BRIDGE} addrgenmode none && ip link set {BRIDGE} up");
            configure.push((strings(&["sh", "-c", &on]), "switched on".into()));
        }
        if node.interfaces.is_empty() {
            args.extend(strings(&["--network", "none"]));
        }
        args.push(node.image.clone());
        self.step(args, format!("{} {}", node.kind.id(), node.name), Role::CreateContainer(c.clone()));

        for (path, content) in &node.files {
            self.out.steps.push(Step {
                args: vec!["cp".into(), FILE.into(), format!("{c}:{path}")],
                why: format!("{}: {path}", node.name),
                role: Role::Prepare(c.clone()),
                content: Some(content.clone()),
            });
        }
        self.step(strings(&["start", &c]), format!("start {}", node.name), Role::Start(c.clone()));

        for route in &node.routes {
            configure.push((route_command(self.plan, route), route.to_string()));
        }
        if !node.masquerade.is_empty() {
            let mut table = String::from(
                "add table inet lab; add chain inet lab out { type nat hook postrouting priority 100; }",
            );
            for i in &node.masquerade {
                table += &format!("; add rule inet lab out oifname \"{i}\" masquerade");
            }
            configure.push((vec!["nft".into(), table], "NAT towards the outside".into()));
        }
        match node.dhcp {
            Some(Dhcp::Server) => {
                configure.push((dhcp_server_command(), "hands out addresses, and answers for names".into()));
            }
            Some(Dhcp::Client) => {
                configure.push((dhcp_client_command(node), "asks for its addresses".into()))
            }
            None => {}
        }
        for (command, why) in configure {
            let args = [strings(&["exec", &c]), command].concat();
            self.step(args, format!("{}: {why}", node.name), Role::Configure(c.clone()));
        }
        let lines = host_lines(self.plan, &node.name);
        if !lines.is_empty() {
            let command = hosts_command(lines, node.dhcp == Some(Dhcp::Server));
            let args = [strings(&["exec", &c]), command].concat();
            self.step(args, format!("{}: the names of the others", node.name), Role::Names(c.clone()));
        }
        // Last, so that they find everything in its place.
        for command in &node.run {
            let args = strings(&["exec", &c, "sh", "-c", command]);
            self.step(args, format!("{}: yours", node.name), Role::Configure(c.clone()));
        }
    }

    /// The addresses to ask the engine for, and what to run once the node is up.
    fn interface(
        &mut self,
        node: &PlanNode,
        net: &PlanNetwork,
        i: &PlanInterface,
    ) -> (Vec<IpAddr>, Vec<(Vec<String>, String)>) {
        let ip = |verb: &str, a: IpNet| address_command(verb, a, &i.name);
        if let Some(port) = &i.port {
            return (Vec::new(), vec![(port_command(&i.name, port), format!("{} is {port}", i.name))]);
        }
        let flush = strings(&["ip", "addr", "flush", "dev", &i.name, "scope", "global"]);
        let client = node.dhcp == Some(Dhcp::Client);
        if self.addressing(net) == Addressing::Lab && client {
            return (Vec::new(), vec![(flush, format!("{} starts without an address", i.name))]);
        }
        if self.addressing(net) == Addressing::Lab {
            let mut first = Vec::new();
            if self.flavor == Flavor::Docker {
                first.push((flush, format!("{} drops the address docker insists on", i.name)));
            }
            let add = i.addresses.iter().map(|a| (ip("replace", *a), format!("{} is {a}", i.name)));
            first.extend(add);
            return (Vec::new(), first);
        }
        let mut ask = Vec::new();
        let mut after = Vec::new();
        let nth = self.plan.nodes.iter().filter(|n| n.interface_on(&net.name).is_some());
        let nth = nth.take_while(|n| n.name != node.name).count() as u32;
        for subnet in &net.subnets {
            let family = Family::of_net(*subnet);
            if let Some(a) = i.address(family) {
                ask.push(a.addr());
            } else if let Some(spare) = self.spare(net, *subnet, nth) {
                ask.push(spare);
                let a = IpNet::new(spare, subnet.prefix_len()).expect("the subnet's own prefix");
                after.push((
                    ip("del", a),
                    format!("speaks no {family}, but the engine insists on an address"),
                ));
            }
        }
        if client {
            // The engine gives it some all the same, so they are ones that nobody else has.
            after = vec![(flush, format!("{} starts without an address", i.name))];
        }
        (ask, after)
    }

    fn attachment(&self, node: &str, link: &str, interface: &str, addresses: &[IpAddr]) -> String {
        let name = network_name(&self.plan.lab, link);
        let mac = mac(&self.plan.lab, node, link);
        let mut out = match self.flavor {
            Flavor::Podman => format!("{name}:interface_name={interface},mac={mac}"),
            _ => format!(
                "name={name},driver-opt=com.docker.network.endpoint.ifname={interface},mac-address={mac}"
            ),
        };
        for a in addresses {
            let key = if a.is_ipv4() { "ip" } else { "ip6" };
            out += &format!(",{key}={a}");
        }
        out
    }
}

fn quote(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=,@%+".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// A command as a person would type it.
pub fn shell_line(argv: &[String]) -> String {
    argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

impl Artifact {
    pub fn is_ok(&self) -> bool {
        self.diagnostics.iter().all(|d| d.level != networking_lab_core::Level::Error)
    }

    /// The steps as a shell script: the same thing `up` runs, to read or to run by hand.
    pub fn script(&self, program: &str) -> String {
        let mut out = String::from(
            "#!/bin/sh\n# Generated by Networking Lab: the same commands `networking-lab up` runs.\nset -e\n",
        );
        if self.steps.iter().any(|s| s.content.is_some()) {
            out += "tmp=$(mktemp -d)\ntrap 'rm -rf \"$tmp\"' EXIT\n";
        }
        for step in &self.steps {
            out += &format!("\n# {}\n", step.why);
            if let Some(content) = &step.content {
                let mut end = String::from("EOF");
                while content.lines().any(|l| l == end) {
                    end.push('_');
                }
                let newline = if content.ends_with('\n') { "" } else { "\n" };
                out += &format!("cat > \"$tmp/file\" <<'{end}'\n{content}{newline}{end}\n");
            }
            let mut line = String::from(program);
            let mut width = line.len();
            for arg in &step.args {
                let arg = if arg == FILE { "\"$tmp/file\"".to_string() } else { quote(arg) };
                // One flag per line once it gets long, so that the script reads like a config.
                if width > 60 && arg.starts_with('-') {
                    line += " \\\n   ";
                    width = 3;
                }
                width += arg.len() + 1;
                line += &format!(" {arg}");
            }
            out += &line;
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_core::plan;

    const DEMO: &str = include_str!("../../examples/demo.toml");
    const OSPF: &str = include_str!("../../examples/ospf.toml");

    fn art(text: &str, flavor: Flavor) -> Artifact {
        let p = plan(&text.parse().unwrap());
        assert!(p.is_ok(), "{:?}", p.diagnostics);
        render(&p, flavor)
    }

    fn lines(text: &str, flavor: Flavor) -> Vec<String> {
        let a = art(text, flavor);
        assert!(a.is_ok(), "{:?}", a.diagnostics);
        a.steps.iter().map(|s| s.args.join(" ")).collect()
    }

    fn line(lines: &[String], has: &[&str]) -> String {
        let mut found = lines.iter().filter(|l| has.iter().all(|h| l.contains(h)));
        let first = found.next().unwrap_or_else(|| panic!("nothing with {has:?} in {lines:#?}"));
        assert!(found.next().is_none(), "several with {has:?}");
        first.clone()
    }

    fn pair(subnet: &str, members: &str) -> String {
        format!(
            "name='t'\n[nodes]\na={{kind='router'}}\nb={{kind='router'}}\n[[links]]\nname='l'\nsubnet={subnet}\nmembers={members}"
        )
    }

    #[test]
    fn everything_made_carries_the_labs_label() {
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let a = art(DEMO, flavor);
            let made: Vec<_> = a
                .steps
                .iter()
                .filter(|s| matches!(s.role, Role::CreateNetwork(_) | Role::CreateContainer(_)))
                .collect();
            assert_eq!(made.len(), 5);
            assert!(made.iter().all(|s| s.args.contains(&format!("{LABEL_LAB}=demo"))));
        }
    }

    #[test]
    fn interfaces_are_named_and_addressed_at_create() {
        let podman = line(&lines(DEMO, Flavor::Podman), &["create --name demo-r1"]);
        assert!(
            podman.contains("--network demo-pc1-r1:interface_name=eth0,mac=02:5b:fd:8b:4b:c5,ip=10.0.1.1,ip6=2001:db8:1::1"),
            "{podman}"
        );
        assert!(
            podman.contains("--network demo-r1-pc2:interface_name=eth1,mac=02:7f:ab:29:3f:e6,ip=10.0.2.1"),
            "{podman}"
        );
        let docker = line(&lines(DEMO, Flavor::Docker), &["create --name demo-r1"]);
        assert!(
            docker.contains("--network name=demo-pc1-r1,driver-opt=com.docker.network.endpoint.ifname=eth0,mac-address=02:5b:fd:8b:4b:c5,ip=10.0.1.1,ip6=2001:db8:1::1"),
            "{docker}"
        );
    }

    #[test]
    fn a_node_is_told_the_names_of_all_others() {
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let pc1 = line(&lines(DEMO, flavor), &["exec demo-pc1", "/etc/hosts"]);
            assert!(pc1.contains(" 10.0.2.2 pc2 # lab 2001:db8:2::2 pc2 # lab"), "{pc1}");
            assert!(!pc1.contains(" pc1 #"), "{pc1}");
        }
    }

    #[test]
    fn a_mac_address_belongs_to_one_place_in_one_lab() {
        let one = mac("demo", "r1", "pc1-r1");
        for other in [mac("demo", "r1", "r1-pc2"), mac("demo", "pc1", "pc1-r1"), mac("other", "r1", "pc1-r1")]
        {
            assert_ne!(one, other);
        }
    }

    #[test]
    fn routers_forward_both_families_and_hosts_do_not() {
        let l = lines(DEMO, Flavor::Podman);
        let r1 = line(&l, &["create --name demo-r1"]);
        assert!(r1.contains("net.ipv4.ip_forward=1") && r1.contains("net.ipv6.conf.all.forwarding=1"));
        assert!(r1.contains("--cap-add SYS_ADMIN"), "FRR does not start without it");
        let pc1 = line(&l, &["create --name demo-pc1"]);
        assert!(!pc1.contains("forward") && !pc1.contains("SYS_ADMIN"));
    }

    #[test]
    fn podman_gives_its_gateway_the_top_and_docker_needs_none() {
        let podman = line(&lines(DEMO, Flavor::Podman), &["network create", "demo-pc1-r1"]);
        assert!(podman.contains("--internal --ipv6 --subnet 10.0.1.0/24 --gateway 10.0.1.254"), "{podman}");
        assert!(
            podman.contains("--subnet 2001:db8:1::/64 --gateway 2001:db8:1:0:ffff:ffff:ffff:ffff"),
            "{podman}"
        );
        let docker = line(&lines(DEMO, Flavor::Docker), &["network create", "demo-pc1-r1"]);
        assert!(docker.contains("gateway_mode_ipv4=isolated") && !docker.contains("--gateway "), "{docker}");
    }

    #[test]
    fn podman_addresses_a_tight_link_itself() {
        for (subnet, members, addr) in [
            ("'10.0.0.0/30'", "['a','b']", "ip addr replace 10.0.0.2/30 dev eth0"),
            ("'10.0.0.0/31'", "['a','b']", "ip addr replace 10.0.0.1/31 dev eth0"),
            ("'2001:db8::/64'", "['a','b']", "ip addr replace 2001:db8::2/64 dev eth0"),
            ("'10.0.0.0/24'", "{a='auto',b='10.0.0.254'}", "ip addr replace 10.0.0.254/24 dev eth0"),
        ] {
            let l = lines(&pair(subnet, members), Flavor::Podman);
            let net = line(&l, &["network create"]);
            assert!(net.contains("--ipam-driver none") && !net.contains("--subnet"), "{subnet}: {net}");
            line(&l, &["exec t-b", addr]);
            assert!(!line(&l, &["create --name t-b"]).contains(",ip"), "the engine assigns nothing");
        }
        // Two routers share an address, and only a host's way out tells.
        let shared = pair("'10.0.0.0/24'", "['a','b']").replacen("a={", "a={gateway='10.0.0.254',", 1);
        let l = lines(&shared, Flavor::Podman);
        assert!(line(&l, &["network create"]).contains("--ipam-driver none"), "{l:#?}");
    }

    #[test]
    fn docker_does_tight_links_natively() {
        let l = lines(&pair("['10.0.0.0/31','2001:db8::/64']", "['a','b']"), Flavor::Docker);
        assert!(!l.iter().any(|l| l.contains("ip addr")), "{l:#?}");
        let six = line(&lines(&pair("'2001:db8::/64'", "['a','b']"), Flavor::Docker), &["network create"]);
        assert!(six.contains("--ipv4=false --ipv6"), "{six}");
        let a = art(&pair("'2001:db8::/127'", "['a','b']"), Flavor::Docker);
        assert!(!a.is_ok() && a.diagnostics[0].message.contains("/126"), "{:?}", a.diagnostics);
    }

    #[test]
    fn an_address_the_plan_does_not_want_is_taken_away() {
        // Both engines hand out an address per subnet whether asked or not. A spare one is asked
        // for by name, so that it cannot be one that another node needs.
        let text = "name='t'\n[nodes]\nold={ip='ipv4'}\nr={kind='router'}\n\
                    [[links]]\nname='l'\nsubnet=['10.0.0.0/24','2001:db8::/64']\nmembers=['old','r']";
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let l = lines(text, flavor);
            let spare = "2001:db8::ffff:ffff:ffff:fffe";
            assert!(line(&l, &["create --name t-old"]).contains(&format!("ip6={spare}")), "{l:#?}");
            line(&l, &["exec t-old", &format!("ip addr del {spare}/64 dev eth0")]);
        }
    }

    #[test]
    fn routes_say_their_family_and_ipv4_may_go_via_ipv6() {
        let l = lines(DEMO, Flavor::Podman);
        line(&l, &["exec demo-pc1 ip -4 route replace default via 10.0.1.1"]);
        line(&l, &["exec demo-pc1 ip -6 route replace default via 2001:db8:1::1"]);
        let mixed = "name='t'\n[nodes]\na={kind='router',routes=['10.9.0.0/24 via 2001:db8::2']}\nb={kind='router'}\n\
                     [[links]]\nsubnet='2001:db8::/64'\nmembers=['a','b']";
        line(&lines(mixed, Flavor::Docker), &["ip -4 route replace 10.9.0.0/24 via inet6 2001:db8::2"]);
    }

    #[test]
    fn an_external_link_reaches_the_engines_gateway_and_hides_the_lab() {
        let text = "name='t'\n[nodes]\nr={kind='router'}\n\
                    [[links]]\nname='wan'\nexternal=true\nsubnet=['10.0.0.0/24','2001:db8::/64']\nmembers=['r']";
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let l = lines(text, flavor);
            let net = line(&l, &["network create"]);
            assert!(
                !net.contains("--internal")
                    && net.contains("--gateway 10.0.0.254")
                    && !net.contains("isolated")
            );
            line(&l, &["ip -4 route replace default via 10.0.0.254"]);
            line(&l, &["exec t-r nft", "oifname \"eth0\" masquerade"]);
        }
        let clash = text.replace("['r']", "{r='10.0.0.254'}");
        assert!(!art(&clash, Flavor::Podman).is_ok());
    }

    const VLANS: &str = include_str!("../../examples/vlans.toml");

    #[test]
    fn a_link_with_a_switch_only_carries_frames() {
        let net = line(&lines(VLANS, Flavor::Podman), &["network create", "vlans-uplink1"]);
        assert!(net.contains("--internal --ipam-driver none") && !net.contains("--subnet"), "{net}");
        // Docker insists on a subnet. It gets one that is nobody's, and another for each link.
        let l = lines(VLANS, Flavor::Docker);
        let subnet = |link| {
            let net = line(&l, &["network create", &format!("vlans-{link}")]);
            assert!(net.contains("--ipv4=false --ipv6 --subnet fd"), "{net}");
            net.split("--subnet ").nth(1).unwrap().split(' ').next().unwrap().parse::<IpNet>().unwrap()
        };
        assert_ne!(subnet("uplink1"), subnet("uplink2"));
        line(&l, &["exec vlans-staff1 ip addr flush dev eth0 scope global"]);
        assert!(!art(VLANS, Flavor::Nerdctl).is_ok(), "never tried there");
    }

    #[test]
    fn a_switch_is_a_bridge_with_ports_in_vlans() {
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let l = lines(VLANS, flavor);
            line(&l, &["exec vlans-sw1 ip link add br0 type bridge stp_state 1", "priority 4096"]);
            assert!(!line(&l, &["exec vlans-sw2 ip link add br0"]).contains("priority"));
            let trunk = line(&l, &["exec vlans-sw1 sh -c", "eth1 master br0"]);
            assert!(
                trunk.ends_with("vlan add dev eth1 vid 10 && bridge vlan add dev eth1 vid 20"),
                "{trunk}"
            );
            let access = line(&l, &["exec vlans-sw1 sh -c", "eth3 master br0"]);
            assert!(access.ends_with("bridge vlan add dev eth3 vid 10 pvid untagged"), "{access}");
            let sw1 = line(&l, &["create --name vlans-sw1"]);
            assert!(!sw1.contains("forward") && !sw1.contains("SYS_ADMIN"), "{sw1}");
            assert!(!l.iter().any(|l| l.contains("vlans-sw1") && l.contains("/etc/hosts")));
        }
    }

    #[test]
    fn a_router_on_a_trunk_gets_a_leg_in_each_vlan() {
        let l = lines(VLANS, Flavor::Podman);
        let at = |has: &str| l.iter().position(|l| l.contains(has)).unwrap_or_else(|| panic!("{has}"));
        let add = at("exec vlans-r1 ip link add link eth0 name eth0.10 type vlan id 10");
        assert!(add < at("exec vlans-r1 ip link set eth0.10 up"));
        assert!(add < at("exec vlans-r1 ip addr replace 10.90.10.1/24 dev eth0.10"));
        let create = line(&l, &["create --name vlans-r1"]);
        assert_eq!(create.matches("--network").count(), 1, "one cable: {create}");
    }

    const DHCP: &str = "name='t'\n[nodes]\nr={kind='router',dhcp='server',run='ip link add x type dummy'}\n\
        a={dhcp='client'}\nb={dhcp='client',ip='ipv6'}\n\
        [[links]]\nname='l'\nsubnet=['10.0.0.0/24','2001:db8::/64']\nmembers=['r','a','b']";

    #[test]
    fn a_client_is_given_nothing_and_asks() {
        for flavor in [Flavor::Podman, Flavor::Docker] {
            let l = lines(DHCP, flavor);
            let at =
                |has: &str| l.iter().position(|l| l.contains(has)).unwrap_or_else(|| panic!("{has}\n{l:#?}"));
            assert!(at("exec t-a ip addr flush dev eth0") < at("dhcpcd -q -b eth0"));
            assert!(line(&l, &["exec t-b", "dhcpcd"]).contains("dhcpcd -q -b -6 eth0"));
            assert!(
                !l.iter()
                    .any(|l| l.contains("exec t-a") && (l.contains("addr replace") || l.contains("route")))
            );
            // dhcpcd wants it, cannot set it in a container, and finds it set only on some systems.
            let made = line(&l, &["create --name t-a"]);
            assert!(made.contains("--sysctl net.ipv4.conf.default.promote_secondaries=1"), "{made}");
            let own = match flavor {
                Flavor::Podman => "--sysctl net.ipv4.conf.eth0.promote_secondaries=1",
                _ => "endpoint.sysctls=net.ipv4.conf.IFNAME.promote_secondaries=1,",
            };
            assert!(made.contains(own), "{made}");
            assert!(!line(&l, &["create --name t-r"]).contains("promote"));
            line(&l, &["exec t-r", "/etc/hosts", "pkill -HUP -x dnsmasq"]);
            // What a person wants done comes when everything else is.
            assert_eq!(at("ip link add x type dummy"), at("exec t-r sh -c others=") + 1);
        }
        let p = plan(&DHCP.parse().unwrap());
        let on = plug_steps(&p, p.node("a").unwrap(), "l", true);
        assert_eq!(on.len(), 1, "{on:?}");
    }

    #[test]
    fn plugging_in_a_trunk_brings_back_every_leg() {
        let p = plan(&VLANS.parse().unwrap());
        let of = |node: &str, link, on| -> Vec<String> {
            let steps = plug_steps(&p, p.node(node).unwrap(), link, on);
            steps.iter().map(|s| s.args[2..].join(" ")).collect()
        };
        assert_eq!(of("r1", "r1-sw1", false), ["ip link set eth0 down"]);
        let on = of("r1", "r1-sw1", true);
        assert_eq!(on.len(), 7, "{on:#?}");
        assert!(on.contains(&"ip addr replace 2001:db8:920::1/64 dev eth0.20".into()), "{on:#?}");
        assert_eq!(of("sw1", "uplink1", true), ["ip link set eth1 up"]);
    }

    #[test]
    fn files_go_in_before_the_start_and_routes_after() {
        let a = art(OSPF, Flavor::Podman);
        let of: Vec<_> = a
            .steps
            .iter()
            .filter(|s| matches!(&s.role, Role::CreateContainer(c) | Role::Prepare(c) | Role::Start(c) if c == "ospf-r1"))
            .collect();
        let verbs: Vec<_> = of.iter().map(|s| s.args[0].as_str()).collect();
        assert_eq!(verbs, ["create", "cp", "cp", "start"]);
        assert_eq!(of[2].args, ["cp", FILE, "ospf-r1:/etc/frr/frr.conf"]);
        assert!(of[2].content.as_ref().unwrap().contains("router ospf6"));
    }

    #[test]
    fn the_digest_changes_with_the_node_and_only_with_it() {
        let digest = |text: &str, node: &str| {
            let l = line(&lines(text, Flavor::Podman), &["create", &format!("--name ospf-{node} ")]);
            l.split(&format!("{LABEL_DIGEST}=")).nth(1).unwrap().split(' ').next().unwrap().to_string()
        };
        let changed =
            OSPF.replace("r3  = { kind = \"router\", routing = \"ospf\" }", "r3 = { kind = \"router\" }");
        assert_ne!(digest(OSPF, "r3"), digest(&changed, "r3"));
        assert_eq!(digest(OSPF, "pc1"), digest(&changed, "pc1"));
    }

    #[test]
    fn the_script_is_the_same_steps_and_valid_shell() {
        let a = art(OSPF, Flavor::Docker);
        let script = a.script("docker");
        assert_eq!(script.matches("\ndocker ").count(), a.steps.len());
        assert!(!script.contains(FILE));
        let mut sh =
            std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(&mut sh.stdin.take().unwrap(), script.as_bytes()).unwrap();
        assert!(sh.wait().unwrap().success());
    }
}

// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! One lab on one engine.
//!
//! What is there is always asked of the engine, by label, and never remembered. That is what
//! makes a lab started by an earlier run, or by the rendered script, or changed by hand, look
//! exactly as it is.
//!
//! Every `pub fn` in `impl Lab` is a capability, and `cli/tests/parity.rs` fails unless the
//! command line can reach it.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::IpAddr;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ipnet::IpNet;
use networking_lab_core::{Dhcp, Family, Frame, Kind, Plan, PlanNode, Port, default_image};
use serde::Serialize;
use serde_json::Value;

use crate::capture::{self, Capture};
use crate::engine::{Engine, EngineError, QUICK, SLOW};
use crate::path::{Path, is_up, ports, trace};
use crate::render::{
    FILE, HOSTS_MARK, LABEL_DIGEST, LABEL_KIND, LABEL_LAB, LABEL_LINK, LABEL_NODE, LABEL_SUBNETS, Role, Step,
    container_name, host_lines, network_name, node_digest, plug_steps, render, subnets_label,
};

/// With the first tunnel on a machine, the kernel puts these into every node, switched off.
const KERNELS_OWN: [&str; 9] =
    ["erspan0", "gre0", "gretap0", "ip6_vti0", "ip6gre0", "ip6tnl0", "ip_vti0", "sit0", "tunl0"];

/// How many nodes are made at the same time.
const AT_ONCE: usize = 4;

type Result<T = ()> = std::result::Result<T, EngineError>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SeenInterface {
    pub name: String,
    /// Whether its cable is in. [`Lab::unplug`] pulls it.
    pub up: bool,
    /// Without link-local addresses, which every IPv6 interface has.
    pub addresses: Vec<IpNet>,
    /// On a switch, what the spanning tree protocol does with this port: `forwarding`, `blocking`,
    /// or `listening` and `learning` before it forwards.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// On a switch, the VLANs the port is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<Port>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SeenNode {
    pub name: String,
    pub lab: String,
    pub kind: String,
    pub container: String,
    /// The engine's own word.
    pub status: String,
    pub exit_code: i64,
    pub image: String,
    pub digest: String,
    /// The engine's names of the networks it is attached to.
    pub networks: BTreeSet<String>,
    /// The lab's lines in its `/etc/hosts`. None when they cannot be asked for.
    pub hosts: Option<BTreeSet<String>>,
    /// None when they cannot be asked for: it is not running, or its image has no `ip`.
    pub interfaces: Option<Vec<SeenInterface>>,
    /// The engine's `inspect`, untouched.
    #[serde(skip)]
    pub raw: Value,
}

impl SeenNode {
    pub fn is_running(&self) -> bool {
        self.status == "running"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SeenNetwork {
    pub name: String,
    pub lab: String,
    pub link: String,
    /// The subnets it was created for, as its label says.
    pub subnets: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Seen {
    pub nodes: Vec<SeenNode>,
    pub networks: Vec<SeenNetwork>,
}

impl Seen {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.networks.is_empty()
    }
    pub fn node(&self, name: &str) -> Option<&SeenNode> {
        self.nodes.iter().find(|n| n.name == name)
    }
}

/// A difference between the plan and what is there. Reported, never repaired unasked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Drift {
    /// The node or link concerned.
    pub what: String,
    pub message: String,
    pub mend: Mend,
}

/// What makes a difference go away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mend {
    /// Nothing but time: a node still asks for its addresses.
    Wait,
    /// It is a pulled cable. Someone pulled it, and [`Lab::plug`] puts it back.
    Plug,
    /// [`Lab::up`] makes or starts it.
    Up,
    /// [`Lab::recreate`], for the nodes that [`to_recreate`] names.
    Recreate,
    /// [`Lab::prune`] removes it.
    Prune,
}

/// A container the lab did not make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Foreign {
    pub name: String,
    pub image: String,
    pub status: String,
}

/// Whether one node reaches another over one IP version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reach {
    pub from: String,
    pub to: String,
    pub family: Family,
    pub address: IpAddr,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    pub node: String,
    /// `start`, `die`, `destroy`, … as the engine says it.
    pub action: String,
}

/// Follows events until it is dropped.
pub struct Watch {
    child: Arc<Mutex<Child>>,
}

impl Watch {
    /// Blocks until the engine stops sending events.
    pub fn wait(&self) {
        loop {
            if !matches!(self.child.lock().unwrap().try_wait(), Ok(None)) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub struct Lab {
    engine: Arc<Engine>,
    name: String,
}

/// The project's own images and how to build them, in the order they build on each other.
const IMAGES: [(Kind, &str); 3] = [
    (Kind::Host, include_str!("../images/base/Containerfile")),
    (Kind::Router, include_str!("../images/router/Containerfile")),
    (Kind::Server, include_str!("../images/server/Containerfile")),
];

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

impl Lab {
    pub fn new(engine: Arc<Engine>, name: &str) -> Lab {
        Lab { engine, name: name.to_string() }
    }

    /// The names of all labs on an engine.
    pub fn list(engine: &Arc<Engine>) -> Result<Vec<String>> {
        let any = Lab::new(engine.clone(), "");
        let nodes = any.nodes(LABEL_LAB, false)?.into_iter().map(|n| n.lab);
        let names: BTreeSet<_> = nodes.chain(any.networks(LABEL_LAB)?.into_iter().map(|n| n.lab)).collect();
        Ok(names.into_iter().collect())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    fn selector(&self) -> String {
        format!("{LABEL_LAB}={}", self.name)
    }

    /// Everything that carries this lab's label, whoever made it.
    pub fn observe(&self) -> Result<Seen> {
        Ok(Seen { nodes: self.nodes(&self.selector(), true)?, networks: self.networks(&self.selector())? })
    }

    fn inspect(&self, what: &str, list: &[&str], label: &str) -> Result<Vec<Value>> {
        let filter = format!("label={label}");
        let ids = self.engine.read(&strings(&[list, &["-q", "--filter", &filter]].concat()))?;
        if ids.exit != 0 {
            return Err(EngineError(format!("cannot list {what}s: {}", ids.stderr.trim())));
        }
        let ids: Vec<&str> = ids.stdout.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // Something removed in between makes this fail, but the rest is still printed.
        let out = self.engine.read(&strings(&[&[what, "inspect"], &ids[..]].concat()))?;
        serde_json::from_str(&out.stdout)
            .map_err(|e| EngineError(format!("cannot read what the engine says about a {what}: {e}")))
    }

    fn nodes(&self, label: &str, with_addresses: bool) -> Result<Vec<SeenNode>> {
        let list = self.inspect("container", &["ps", "-a"], label)?;
        let mut nodes: Vec<SeenNode> = list.into_iter().map(seen_node).collect();
        if with_addresses {
            thread::scope(|s| {
                for n in nodes.iter_mut().filter(|n| n.is_running()) {
                    s.spawn(|| (n.interfaces, n.hosts) = self.look_inside(&n.container).unzip());
                }
            });
        }
        nodes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(nodes)
    }

    /// One question for both, because each costs a new process in the node.
    fn look_inside(&self, container: &str) -> Option<(Vec<SeenInterface>, BTreeSet<String>)> {
        let script =
            format!("ip -j -d addr; bridge -j vlan 2> /dev/null; grep '{HOSTS_MARK}$' /etc/hosts || true");
        let out = self.engine.read(&strings(&["exec", container, "sh", "-c", &script])).ok()?;
        let mut answers = serde_json::Deserializer::from_str(&out.stdout).into_iter::<Vec<Value>>();
        let list = answers.next()?.ok()?;
        let mut end = answers.byte_offset();
        // None where the image has no `bridge`. A port in no VLAN is left out of its answer.
        let mut vlans = None;
        if let Some(Ok(all)) = answers.next() {
            (vlans, end) = (Some(all), answers.byte_offset());
        }
        let hosts = out.stdout[end..].lines().filter(|l| !l.is_empty());
        let hosts = hosts.map(str::to_string).collect();
        let is_ours = |i: &SeenInterface| i.name != "lo" && (i.up || !KERNELS_OWN.contains(&i.name.as_str()));
        let read = |i: &Value| SeenInterface {
            state: i["linkinfo"]["info_slave_data"]["state"].as_str().map(str::to_string),
            port: vlans.as_ref().filter(|_| i["linkinfo"]["info_slave_kind"] == "bridge").map(|all| {
                let mine = all.iter().find(|v| v["ifname"] == i["ifname"]);
                read_port(mine.unwrap_or(&Value::Null))
            }),
            name: text(&i["ifname"]),
            up: is_up(i),
            addresses: i["addr_info"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["scope"] == "global")
                .filter_map(|a| {
                    IpNet::new(a["local"].as_str()?.parse().ok()?, a["prefixlen"].as_u64()? as u8).ok()
                })
                .collect(),
        };
        Some((list.iter().map(read).filter(is_ours).collect(), hosts))
    }

    fn networks(&self, label: &str) -> Result<Vec<SeenNetwork>> {
        let list = self.inspect("network", &["network", "ls"], label)?;
        let mut networks: Vec<_> = list
            .iter()
            .map(|n| {
                // podman writes `name` and `labels`, docker `Name` and `Labels`.
                let get =
                    |low: &str, high: &str| if n[low].is_null() { n[high].clone() } else { n[low].clone() };
                let labels = get("labels", "Labels");
                SeenNetwork {
                    name: text(&get("name", "Name")),
                    lab: text(&labels[LABEL_LAB]),
                    link: text(&labels[LABEL_LINK]),
                    subnets: text(&labels[LABEL_SUBNETS]),
                }
            })
            .collect();
        networks.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(networks)
    }

    /// Containers the lab did not make, for a view of everything on the engine.
    pub fn foreign(&self) -> Result<Vec<Foreign>> {
        let format = "{{.Names}}\t{{.Image}}\t{{.Status}}";
        let all = self.engine.read(&strings(&["ps", "-a", "--format", format]))?;
        let ours = format!("label={}", self.selector());
        let ours = self.engine.read(&strings(&["ps", "-a", "--filter", &ours, "--format", format]))?;
        let ours: Vec<&str> = ours.stdout.lines().collect();
        let read = |line: &str| {
            let mut fields = line.split('\t').map(str::to_string);
            Some(Foreign { name: fields.next()?, image: fields.next()?, status: fields.next()? })
        };
        Ok(all.stdout.lines().filter(|l| !ours.contains(l)).filter_map(read).collect())
    }

    /// Makes what is missing and starts what has stopped. What is running stays as it is, even
    /// where it differs from the plan: [`drift`] tells, and [`Lab::recreate`] acts.
    pub fn up(&self, plan: &Plan) -> Result {
        self.bring_up(plan, &self.observe()?)
    }

    /// Removes nodes and makes them again from the plan. No names means the whole lab.
    pub fn recreate(&self, plan: &Plan, nodes: &[String]) -> Result {
        if let Some(n) = nodes.iter().find(|n| plan.node(n).is_none()) {
            return Err(EngineError(format!("no node called {n} in the topology")));
        }
        if nodes.is_empty() {
            self.check_plan(plan)?;
            self.down()?;
            return self.bring_up(plan, &Seen::default());
        }
        self.remake(plan, nodes, false)
    }

    /// Removes what the plan no longer has, as [`leftovers`] lists it, makes the named nodes again
    /// and brings the lab up. A network that a node which stays is still on is left.
    pub fn prune(&self, plan: &Plan, again: &[String]) -> Result {
        if let Some(n) = again.iter().find(|n| plan.node(n).is_none()) {
            return Err(EngineError(format!("no node called {n} in the topology")));
        }
        self.remake(plan, again, true)
    }

    fn remake(&self, plan: &Plan, again: &[String], prune: bool) -> Result {
        self.check_plan(plan)?;
        let seen = self.observe()?;
        let (gone, stays): (Vec<_>, Vec<_>) = seen
            .nodes
            .iter()
            .cloned()
            .partition(|n| again.contains(&n.name) || prune && plan.node(&n.name).is_none());
        let (free, kept): (Vec<_>, Vec<_>) = seen.networks.iter().cloned().partition(|net| {
            let unused = !stays.iter().any(|n| n.networks.contains(&net.name));
            let named = again.iter().any(|n| planned_on(plan, net).any(|p| p == n));
            unused && (prune && !is_planned(plan, net) || named && is_stale(plan, net))
        });
        let rest = Seen { nodes: stays, networks: kept };
        // Nothing is removed that could not be made again.
        refuse_stale(plan, &rest)?;
        for n in &gone {
            self.engine.run(&strings(&["rm", "-f", &n.container]), QUICK)?;
        }
        for n in &free {
            self.engine.run(&strings(&["network", "rm", &n.name]), QUICK)?;
        }
        self.bring_up(plan, &rest)
    }

    fn check_plan(&self, plan: &Plan) -> Result<Vec<Step>> {
        let artifact = render(plan, self.engine.flavor());
        let problems: Vec<_> = plan.diagnostics.iter().chain(&artifact.diagnostics).collect();
        if plan.is_ok() && artifact.is_ok() {
            return Ok(artifact.steps);
        }
        let list: Vec<_> = problems.iter().map(|d| d.to_string()).collect();
        Err(EngineError(format!("this topology cannot run on {}\n{}", self.engine.name(), list.join("\n"))))
    }

    fn bring_up(&self, plan: &Plan, seen: &Seen) -> Result {
        let steps = self.check_plan(plan)?;
        let has_network = |name: &str| seen.networks.iter().any(|n| n.name == name);
        let find = |name: &str| seen.nodes.iter().find(|n| n.container == name);

        // All the refusals come before the first change.
        refuse_stale(plan, seen)?;
        for step in &steps {
            let (what, name) = match &step.role {
                Role::CreateNetwork(n) if !has_network(n) => ("network", n),
                Role::CreateContainer(c) if find(c).is_none() => ("container", c),
                _ => continue,
            };
            if self.engine.read(&strings(&[what, "inspect", name]))?.exit == 0 {
                return Err(EngineError(format!(
                    "a {what} called {name} already exists and is not part of this lab, so it is left alone; \
                     rename or remove it"
                )));
            }
        }
        for (kind, _) in IMAGES {
            let image = default_image(kind);
            if plan.nodes.iter().any(|n| n.image == image) && !self.has_image(image)? {
                self.engine.run_streaming(&strings(&["pull", image])).map_err(|e| {
                    EngineError(format!("{e}\n`networking-lab build` builds the images here instead"))
                })?;
            }
        }

        let run = |step: &Step| {
            let run = match &step.role {
                Role::CreateNetwork(n) => !has_network(n),
                Role::CreateContainer(c) | Role::Prepare(c) => find(c).is_none(),
                Role::Start(c) | Role::Configure(c) => find(c).is_none_or(|n| !n.is_running()),
                // The one thing kept up to date in a node that runs: who else there is.
                Role::Names(c) => {
                    let is = find(c).filter(|n| n.is_running()).and_then(|n| n.hosts.as_ref());
                    let node = plan.nodes.iter().find(|n| container_name(&plan.lab, &n.name) == *c);
                    let wanted = node.map(|n| host_lines(plan, &n.name)).unwrap_or_default();
                    is.is_none_or(|is| *is != wanted.into_iter().collect())
                }
            };
            if run { self.run(step) } else { Ok(()) }
        };
        let (networks, nodes): (Vec<_>, Vec<_>) =
            steps.iter().partition(|s| matches!(s.role, Role::CreateNetwork(_)));
        networks.into_iter().try_for_each(run)?;
        // With the networks there no node waits for another, so several are made at a time. The
        // steps of one stay in order.
        let nodes: Vec<_> = nodes.chunk_by(|_, b| !matches!(b.role, Role::CreateContainer(_))).collect();
        let next = AtomicUsize::new(0);
        let work = || {
            while let Some(node) = nodes.get(next.fetch_add(1, Ordering::Relaxed)) {
                if let Err(e) = node.iter().try_for_each(|s| run(s)) {
                    // The others stop after the node they are at.
                    next.store(nodes.len(), Ordering::Relaxed);
                    return Err(e);
                }
            }
            Ok(())
        };
        thread::scope(|s| {
            let threads: Vec<_> = (0..AT_ONCE.min(nodes.len())).map(|_| s.spawn(work)).collect();
            threads.into_iter().try_for_each(|t| t.join().expect("running a command does not panic"))
        })
    }
    fn run(&self, step: &Step) -> Result {
        // Creating a container may pull its image.
        let timeout = if matches!(step.role, Role::CreateContainer(_)) { SLOW } else { QUICK };
        let Some(content) = &step.content else {
            return self.engine.run(&step.args, timeout).map(|_| ());
        };
        let io = |e: std::io::Error| EngineError(format!("cannot write a temporary file: {e}"));
        let mut file = tempfile::NamedTempFile::new().map_err(io)?;
        file.write_all(content.as_bytes()).map_err(io)?;
        // Temporary files are private, but FRR reads its configuration as its own user.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file().set_permissions(std::fs::Permissions::from_mode(0o644)).map_err(io)?;
        }
        let path = file.path().to_string_lossy().into_owned();
        let args: Vec<_> =
            step.args.iter().map(|a| if a == FILE { path.clone() } else { a.clone() }).collect();
        self.engine.run(&args, timeout).map(|_| ())
    }

    fn has_image(&self, image: &str) -> Result<bool> {
        Ok(self.engine.read(&strings(&["image", "inspect", image]))?.exit == 0)
    }

    /// Builds one of the project's images, and first those it is based on if they are missing.
    /// It gets the published image's name, so that a lab uses it. The registry may be left out.
    pub fn build(&self, image: &str) -> Result {
        let Some(at) = IMAGES.iter().position(|(k, _)| {
            let name = default_image(*k);
            name == image || name.rsplit('/').next() == Some(image)
        }) else {
            let ours: Vec<_> = IMAGES.iter().map(|(k, _)| default_image(*k)).collect();
            return Err(EngineError(format!(
                "{image} is not one of the project's images: {}",
                ours.join(", ")
            )));
        };
        let image = default_image(IMAGES[at].0);
        if at > 0 && !self.has_image(default_image(IMAGES[0].0))? {
            self.build(default_image(IMAGES[0].0))?;
        }
        let io = |e: std::io::Error| EngineError(format!("cannot write the Containerfile: {e}"));
        let dir = tempfile::tempdir().map_err(io)?;
        let file = dir.path().join("Containerfile");
        std::fs::write(&file, IMAGES[at].1).map_err(io)?;
        let (file, dir) = (file.to_string_lossy(), dir.path().to_string_lossy());
        self.engine.run_streaming(&strings(&["build", "-t", image, "-f", &file, &dir]))
    }

    /// Removes everything that carries the lab's label. Ask first: this is not undone.
    pub fn down(&self) -> Result {
        for n in self.nodes(&self.selector(), false)? {
            self.engine.run(&strings(&["rm", "-f", &n.container]), QUICK)?;
        }
        for n in self.networks(&self.selector())? {
            self.engine.run(&strings(&["network", "rm", &n.name]), QUICK)?;
        }
        Ok(())
    }

    /// Pings from every node to every other, over each IP version both have, until all answer
    /// or `patience` runs out. Routing protocols need a moment.
    pub fn check(&self, plan: &Plan, patience: Duration) -> Result<Vec<Reach>> {
        let mut all = Vec::new();
        for from in &plan.nodes {
            for to in plan.nodes.iter().filter(|n| n.name != from.name) {
                for family in Family::ALL {
                    if let (Some(_), Some(address)) = (from.address(family), to.address(family)) {
                        let (from, to) = (from.name.clone(), to.name.clone());
                        all.push(Reach { from, to, family, address, ok: false });
                    }
                }
            }
        }
        let deadline = Instant::now() + patience;
        loop {
            let mut targets: HashMap<&str, Vec<String>> = HashMap::new();
            for r in all.iter().filter(|r| !r.ok) {
                targets.entry(&r.from).or_default().push(r.address.to_string());
            }
            let answers: Vec<Result<(String, String)>> = thread::scope(|s| {
                let ping = |(from, to): (&str, Vec<String>)| {
                    let script = format!(
                        "for a in {}; do (ping -n -c1 -W1 $a >/dev/null 2>&1 && echo ok $a) & done; wait",
                        to.join(" ")
                    );
                    let container = container_name(&self.name, from);
                    let out = self.engine.read(&strings(&["exec", &container, "sh", "-c", &script]))?;
                    if out.exit != 0 {
                        return Err(EngineError(format!("cannot ping from {from}: {}", out.stderr.trim())));
                    }
                    Ok((from.to_string(), out.stdout))
                };
                let threads: Vec<_> = targets.into_iter().map(|t| s.spawn(move || ping(t))).collect();
                threads.into_iter().map(|t| t.join().expect("pinging does not panic")).collect()
            });
            for answer in answers {
                let (from, out) = answer?;
                for r in all.iter_mut().filter(|r| r.from == from) {
                    r.ok |= out.lines().any(|l| l.strip_prefix("ok ") == Some(&r.address.to_string()));
                }
            }
            if all.iter().all(|r| r.ok) || Instant::now() >= deadline {
                return Ok(all);
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// Which way packets go from one node to another, over each IP version both have, and why
    /// they stop where they do.
    pub fn path(&self, plan: &Plan, from: &str, to: &str) -> Result<Vec<Path>> {
        let find = |name: &str| {
            plan.node(name).ok_or_else(|| EngineError(format!("no node called {name} in the topology")))
        };
        let (from, to) = (find(from)?, find(to)?);
        if from.name == to.name {
            return Err(EngineError(format!("{} does not need a way to itself", from.name)));
        }
        let ask = |node: &str, command: &[&str]| {
            let container = container_name(&self.name, node);
            self.engine.read(&strings(&[&["exec", &container], command].concat()))
        };
        let shared = Family::ALL.into_iter().filter(|f| from.address(*f).is_some());
        let shared: Vec<_> = shared.filter_map(|f| Some((f, to.address(f)?))).collect();
        if shared.is_empty() {
            return Err(EngineError(format!("{} and {} share no IP version", from.name, to.name)));
        }
        let ports = &ports(plan, &ask);
        thread::scope(|s| {
            let look =
                |(family, address)| s.spawn(move || trace(plan, from, to, family, address, ports, &ask));
            let threads: Vec<_> = shared.into_iter().map(look).collect();
            threads.into_iter().map(|t| t.join().expect("tracing does not panic")).collect()
        })
    }

    /// Pulls a link's cables out of the nodes that run, or only out of the named one. A node
    /// that is started again has them back in.
    pub fn unplug(&self, plan: &Plan, link: &str, node: Option<&str>) -> Result {
        self.set_plugs(plan, link, node, false)
    }

    /// Puts cables back, and with them the addresses and routes that went when they were pulled.
    pub fn plug(&self, plan: &Plan, link: &str, node: Option<&str>) -> Result {
        self.set_plugs(plan, link, node, true)
    }

    fn set_plugs(&self, plan: &Plan, link: &str, node: Option<&str>, on: bool) -> Result {
        if !plan.networks.iter().any(|n| n.name == link) {
            return Err(EngineError(format!("no link called {link} in the topology")));
        }
        let on_link = || plan.nodes.iter().filter(|n| n.interface_on(link).is_some());
        if let Some(n) = node.filter(|name| !on_link().any(|n| n.name == *name)) {
            return Err(EngineError(format!("{n} is not on {link}")));
        }
        let there = self.nodes(&self.selector(), false)?;
        let runs = |name: &str| there.iter().any(|n| n.name == name && n.is_running());
        let ends: Vec<_> = on_link().filter(|n| node.is_none_or(|name| n.name == name)).collect();
        if !ends.iter().any(|n| runs(&n.name)) {
            return Err(EngineError(match node {
                Some(n) => format!("{n} is not running"),
                None => format!("no node on {link} is running"),
            }));
        }
        for n in ends.into_iter().filter(|n| runs(&n.name)) {
            for step in plug_steps(plan, n, link, on) {
                self.run(&step)?;
            }
        }
        Ok(())
    }

    /// Calls back, on another thread, whenever a node starts, stops or disappears.
    pub fn watch(&self, mut tell: impl FnMut(Event) + Send + 'static) -> Result<Watch> {
        let label = format!("label={}", self.selector());
        let mut child = Command::new(self.engine.program())
            .args(["events", "--filter", "type=container", "--filter", &label, "--format", "json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| EngineError(format!("cannot follow events: {e}")))?;
        let lines = BufReader::new(child.stdout.take().expect("piped"));
        thread::spawn(move || {
            lines.lines().map_while(|l| l.ok()).filter_map(|l| parse_event(&l)).for_each(&mut tell);
        });
        Ok(Watch { child: Arc::new(Mutex::new(child)) })
    }

    /// Sees every frame on every cable of the nodes that run, until it is dropped. Calls back
    /// on other threads. Each frame comes twice, from where it leaves and from where it arrives.
    pub fn packets(&self, plan: &Plan, tell: impl Fn(Frame) + Clone + Send + 'static) -> Result<Capture> {
        let there = self.nodes(&self.selector(), false)?;
        let runs = |c: &str| there.iter().any(|n| n.container == c && n.is_running());
        let look = |n: &PlanNode| {
            let container = container_name(&self.name, &n.name);
            let mut command = Command::new(self.engine.program());
            command.args(["exec", "-i", &container, "sh", "-c", &capture::script(n)]);
            (!n.interfaces.is_empty() && runs(&container)).then(|| (n.clone(), command))
        };
        let nodes: Vec<_> = plan.nodes.iter().filter_map(look).collect();
        if nodes.is_empty() {
            return Err(EngineError(format!("no node of {} is running", self.name)));
        }
        capture::start(nodes, tell)
    }

    fn container(&self, node: &str) -> Result<SeenNode> {
        let nodes = self.nodes(&self.selector(), false)?;
        nodes.into_iter().find(|n| n.name == node || n.container == node).ok_or_else(|| {
            EngineError(format!("no node called {node} in lab {} on {}", self.name, self.engine.name()))
        })
    }

    /// Everything the engine knows about a node, unchanged.
    pub fn inspect_node(&self, node: &str) -> Result<Value> {
        Ok(self.container(node)?.raw)
    }

    /// What to run for a terminal on a node, or for a command there. The shell runs it, because
    /// a terminal belongs to the shell.
    pub fn exec_command(&self, node: &str, command: &[String], terminal: bool) -> Result<Vec<String>> {
        let n = self.container(node)?;
        let program = self.engine.program().to_string_lossy().into_owned();
        let flag = if terminal { "-it" } else { "-i" };
        let default = if n.kind == Kind::Router.id() { "vtysh" } else { "bash" };
        let mut argv = vec![program, "exec".into(), flag.into(), n.container];
        match command {
            [] => argv.push(default.into()),
            _ => argv.extend_from_slice(command),
        }
        Ok(argv)
    }

    /// What to run to see a node's output.
    pub fn logs_command(&self, node: &str, follow: bool) -> Result<Vec<String>> {
        let n = self.container(node)?;
        let mut argv = vec![self.engine.program().to_string_lossy().into_owned(), "logs".into()];
        if follow {
            argv.push("-f".into());
        }
        argv.push(n.container);
        Ok(argv)
    }
}

fn seen_node(raw: Value) -> SeenNode {
    let labels = &raw["Config"]["Labels"];
    let networks = raw["NetworkSettings"]["Networks"].as_object();
    SeenNode {
        name: text(&labels[LABEL_NODE]),
        lab: text(&labels[LABEL_LAB]),
        kind: text(&labels[LABEL_KIND]),
        digest: text(&labels[LABEL_DIGEST]),
        // Docker writes a slash in front.
        container: text(&raw["Name"]).trim_start_matches('/').to_string(),
        status: text(&raw["State"]["Status"]),
        exit_code: raw["State"]["ExitCode"].as_i64().unwrap_or_default(),
        image: text(&raw["Config"]["Image"]),
        networks: networks.map(|n| n.keys().cloned().collect()).unwrap_or_default(),
        hosts: None,
        interfaces: None,
        raw,
    }
}

/// None for what is not about a node starting or stopping, our own questions included.
fn parse_event(line: &str) -> Option<Event> {
    let e: Value = serde_json::from_str(line).ok()?;
    let action = [&e["Action"], &e["Status"], &e["status"]].into_iter().find_map(|a| a.as_str())?;
    if action.starts_with("exec") || action.starts_with("health") {
        return None;
    }
    let node =
        [&e["Actor"]["Attributes"], &e["Attributes"]].into_iter().find_map(|a| a[LABEL_NODE].as_str())?;
    Some(Event { node: node.to_string(), action: action.to_string() })
}

/// One port as `bridge -j vlan` describes it.
fn read_port(raw: &Value) -> Port {
    let mut port = Port { untagged: None, tagged: Vec::new() };
    for v in raw["vlans"].as_array().into_iter().flatten() {
        let first = v["vlan"].as_u64().unwrap_or(0) as u16;
        if v["flags"].as_array().is_some_and(|f| f.iter().any(|f| f == "PVID")) {
            port.untagged = Some(first);
        } else {
            port.tagged.extend(first..=v["vlanEnd"].as_u64().map_or(first, |e| e as u16));
        }
    }
    port
}

/// The ends that the spanning tree protocol keeps closed: a link and a switch on it.
pub fn closed(plan: &Plan, seen: &Seen) -> BTreeSet<(String, String)> {
    in_state(plan, seen, |i| i.up && i.state.as_deref() == Some("blocking"))
}

/// Whether a node that asks for its addresses has not been given them all yet.
pub fn asking(plan: &Plan, seen: &Seen) -> bool {
    let waits = |node: &PlanNode| {
        let runs = seen.node(&node.name).filter(|n| n.is_running());
        let there = runs.and_then(|n| n.interfaces.as_ref());
        node.interfaces.iter().any(|i| {
            let is = there.into_iter().flatten().find(|s| s.name == i.name && s.up);
            is.is_some_and(|s| i.addresses.iter().any(|a| !s.addresses.iter().any(|b| b.addr() == a.addr())))
        })
    };
    plan.nodes.iter().filter(|n| n.dhcp == Some(Dhcp::Client)).any(waits)
}

/// Whether something still changes by itself: a switch decides what to do with a port, or a node
/// asks for its addresses. It takes seconds, and nobody says when it is done.
pub fn settles(plan: &Plan, seen: &Seen) -> bool {
    let young = |i: &SeenInterface| matches!(i.state.as_deref(), Some("listening" | "learning"));
    asking(plan, seen)
        || seen.nodes.iter().filter(|n| n.is_running()).flat_map(|n| n.interfaces.iter().flatten()).any(young)
}

/// The ends that are pulled out: a link and a node on it.
pub fn unplugged(plan: &Plan, seen: &Seen) -> BTreeSet<(String, String)> {
    in_state(plan, seen, |i| !i.up)
}

fn in_state(plan: &Plan, seen: &Seen, is: impl Fn(&SeenInterface) -> bool) -> BTreeSet<(String, String)> {
    let there = |node: &str, interface: &str| {
        let interfaces = seen.node(node).and_then(|n| n.interfaces.as_ref());
        interfaces.into_iter().flatten().any(|i| i.name == interface && is(i))
    };
    let ends = plan.nodes.iter().flat_map(|n| n.interfaces.iter().map(move |i| (n, i)));
    ends.filter(|(n, i)| there(&n.name, &i.name)).map(|(n, i)| (i.link.clone(), n.name.clone())).collect()
}

fn is_planned(plan: &Plan, net: &SeenNetwork) -> bool {
    plan.networks.iter().any(|n| network_name(&plan.lab, &n.name) == net.name)
}

/// Whether a network was made for other subnets than the plan says.
fn is_stale(plan: &Plan, net: &SeenNetwork) -> bool {
    let planned = plan.networks.iter().find(|n| network_name(&plan.lab, &n.name) == net.name);
    planned.is_some_and(|n| subnets_label(n) != net.subnets)
}

/// The nodes the plan puts on a network.
fn planned_on<'a>(plan: &'a Plan, net: &'a SeenNetwork) -> impl Iterator<Item = &'a String> {
    let on = |n: &&PlanNode| n.interfaces.iter().any(|i| network_name(&plan.lab, &i.link) == net.name);
    plan.nodes.iter().filter(on).map(|n| &n.name)
}

/// The nodes that are on a network, or that the plan puts there.
fn all_on(plan: &Plan, seen: &Seen, net: &SeenNetwork) -> BTreeSet<String> {
    let there = seen.nodes.iter().filter(|n| n.networks.contains(&net.name)).map(|n| &n.name);
    there.chain(planned_on(plan, net)).cloned().collect()
}

/// No engine puts a node on a network that lacks its subnet.
fn refuse_stale(plan: &Plan, seen: &Seen) -> Result {
    let stale = seen.networks.iter().filter(|net| is_stale(plan, net));
    for net in stale {
        if planned_on(plan, net).any(|n| seen.node(n).is_none()) {
            let all: Vec<_> = all_on(plan, seen, net).into_iter().collect();
            return Err(EngineError(format!(
                "the subnets of {} have changed, and its network can only be replaced together with every node \
                 on it: {}",
                net.link,
                all.join(", ")
            )));
        }
    }
    Ok(())
}

/// The engine's names for what the plan no longer has and nothing that stays is using: first
/// containers, then networks. `again` are the nodes that are made again at the same time.
pub fn leftovers(plan: &Plan, seen: &Seen, again: &[String]) -> Vec<String> {
    let (gone, stays): (Vec<_>, Vec<_>) = seen.nodes.iter().partition(|n| plan.node(&n.name).is_none());
    let used =
        |net: &SeenNetwork| stays.iter().any(|n| !again.contains(&n.name) && n.networks.contains(&net.name));
    let networks = seen.networks.iter().filter(|n| !is_planned(plan, n) && !used(n));
    gone.iter().map(|n| n.container.clone()).chain(networks.map(|n| n.name.clone())).collect()
}

/// The nodes to make again so that the lab is as planned.
pub fn to_recreate(plan: &Plan, seen: &Seen) -> BTreeSet<String> {
    let changed = drift(plan, seen).into_iter().filter(|d| d.mend == Mend::Recreate).map(|d| d.what);
    let stale = seen.networks.iter().filter(|net| is_stale(plan, net));
    let all = changed.chain(stale.flat_map(|net| all_on(plan, seen, net)));
    all.filter(|n| plan.node(n).is_some()).collect()
}

/// Where reality differs from the plan.
pub fn drift(plan: &Plan, seen: &Seen) -> Vec<Drift> {
    let mut out = Vec::new();
    let mut say = |what: &str, mend: Mend, message: String| {
        out.push(Drift { what: what.to_string(), message, mend });
    };

    for net in &plan.networks {
        let name = network_name(&plan.lab, &net.name);
        match seen.networks.iter().find(|n| n.name == name) {
            None => say(&net.name, Mend::Up, "not there".into()),
            Some(n) if n.subnets != subnets_label(net) => {
                say(
                    &net.name,
                    Mend::Recreate,
                    format!("made for {}, the topology says {}", n.subnets, subnets_label(net)),
                );
            }
            Some(_) => {}
        }
    }
    for net in &seen.networks {
        if !is_planned(plan, net) {
            say(&net.link, Mend::Prune, "is there but not in the topology".into());
        }
    }

    for node in &plan.nodes {
        let what = &node.name;
        let Some(n) = seen.node(what) else {
            say(what, Mend::Up, "not there".into());
            continue;
        };
        if !n.is_running() {
            say(what, Mend::Up, format!("{} ({})", n.status, n.exit_code));
        }
        if n.digest != node_digest(node) {
            say(what, Mend::Recreate, "the topology has changed since it was made".into());
        }
        if n.image != node.image && !n.image.ends_with(&format!("/{}", node.image)) {
            say(what, Mend::Recreate, format!("runs {}, the topology says {}", n.image, node.image));
        }
        let wanted: BTreeSet<_> = node.interfaces.iter().map(|i| network_name(&plan.lab, &i.link)).collect();
        for missing in wanted.difference(&n.networks) {
            say(what, Mend::Recreate, format!("not attached to {missing}"));
        }
        for extra in n.networks.difference(&wanted).filter(|n| *n != "none") {
            say(what, Mend::Recreate, format!("attached to {extra}, which the topology does not say"));
        }
        let wanted: BTreeSet<String> = host_lines(plan, what).into_iter().collect();
        let other = n.hosts.iter().flat_map(|h| wanted.symmetric_difference(h));
        let other: BTreeSet<&str> = other.filter_map(|l| l.split(' ').nth(1)).collect();
        if !other.is_empty() {
            let list = other.into_iter().collect::<Vec<_>>().join(", ");
            say(what, Mend::Up, format!("its /etc/hosts is out of date for {list}"));
        }
        let Some(interfaces) = &n.interfaces else { continue };
        for i in &node.interfaces {
            let none = Vec::new();
            let there = interfaces.iter().find(|s| s.name == i.name);
            if there.is_some_and(|s| !s.up) {
                // Said below, and not what is missing because of it.
                continue;
            }
            if let (Some(plan), Some(is)) = (&i.port, there.and_then(|s| s.port.as_ref())) {
                let sorted = |p: &Port| {
                    let mut p = p.clone();
                    p.tagged.sort_unstable();
                    p
                };
                if sorted(plan) != sorted(is) {
                    let is = if is.untagged.is_none() && is.tagged.is_empty() {
                        "in no VLAN".to_string()
                    } else {
                        is.to_string()
                    };
                    say(what, Mend::Recreate, format!("{} is {is}, the plan says {plan}", i.name));
                }
            }
            let has = there.map_or(&none, |s| &s.addresses);
            for family in Family::ALL {
                let there: Vec<_> = has.iter().filter(|a| Family::of_net(**a) == family).collect();
                let list = there.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" and ");
                let client = node.dhcp == Some(Dhcp::Client);
                match i.address(family) {
                    Some(a) if there.contains(&&a) => {}
                    // DHCPv6 gives one address and says nothing of the subnet, which the router
                    // announces.
                    Some(a) if client && there.iter().any(|t| t.addr() == a.addr()) => {}
                    Some(a) if client && there.is_empty() => {
                        say(what, Mend::Wait, format!("{} was not given {a} yet", i.name));
                    }
                    Some(a) if there.is_empty() => {
                        say(what, Mend::Recreate, format!("{} lost its address {a}", i.name))
                    }
                    Some(a) => say(what, Mend::Recreate, format!("{} has {list}, the plan says {a}", i.name)),
                    None if there.is_empty() => {}
                    None => {
                        say(what, Mend::Recreate, format!("{} has {list}, the plan says no {family}", i.name))
                    }
                }
            }
        }
    }
    for n in &seen.nodes {
        if plan.node(&n.name).is_none() {
            say(&n.name, Mend::Prune, format!("is {} but not in the topology", n.status));
        }
    }
    out.extend(unplugged(plan, seen).into_iter().map(|(link, node)| {
        let interface = plan.node(&node).and_then(|n| n.interface_on(&link)).map_or("", |i| &i.name);
        Drift { message: format!("{interface} is unplugged from {link}"), what: node, mend: Mend::Plug }
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::stub;
    use networking_lab_core::plan;
    use std::path::Path;

    const DEMO: &str = include_str!("../../examples/demo.toml");

    fn demo() -> Plan {
        plan(&DEMO.parse().unwrap())
    }

    /// An engine that answers from files in `dir`, and writes what it is asked to `calls`.
    fn lab(dir: &Path) -> Lab {
        let body = r#"
            d=$(dirname "$0"); printf '%s\n' "$*" >> "$d/calls"
            case "$1 $2" in
              "ps "*) cat "$d/ps" 2>/dev/null || true ;;
              "network ls") cat "$d/networks" 2>/dev/null || true ;;
              "container inspect") cat "$d/$3.json" 2>/dev/null || { [ -f "$d/exists" ] && grep -qx "$3" "$d/exists"; } ;;
              "network inspect") grep -qsx "$3" "$d/networks" && cat "$d/networks.json" || { [ -f "$d/exists" ] && grep -qx "$3" "$d/exists"; } ;;
              "image inspect") [ ! -f "$d/noimage" ] || grep -qsx "$3" "$d/built" ;;
              "build "*) echo "$3" >> "$d/built" ;;
              "pull "*) [ ! -f "$d/nopull" ] && echo "$2" >> "$d/built" ;;
              "cp "*) cat "$2" >> "$d/copied" ;;
              "exec "*) grep -qsx -- "$2" "$d/stopped" && { echo "not running" >&2; exit 255; }
                case "$3" in traceroute) cat "$d/$2.trace"; exit 0 ;; esac
                cat "$d/$2.exec" 2>/dev/null; [ ! -f "$d/$2.fails" ] ;;
              "events "*) cat "$d/events"; sleep 20 ;;
            esac"#;
        let engine = Engine::at(&stub(dir, "podman", body), None).unwrap();
        Lab::new(Arc::new(engine), "demo")
    }

    fn calls(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("calls")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    fn changes(dir: &Path) -> Vec<String> {
        let reads = ["ps ", "network ls", "network inspect", "container inspect", "image inspect"];
        calls(dir).into_iter().filter(|c| !reads.iter().any(|r| c.starts_with(r))).collect()
    }

    /// Writes what the engine would say about demo-r1, in podman's or docker's spelling.
    fn put_r1(dir: &Path, status: &str, digest: &str) {
        let json = serde_json::json!([{
            "Id": "abc", "Name": "/demo-r1",
            "Config": { "Image": "ghcr.io/fwilhe2/networking-lab-router:trixie", "Labels": {
                LABEL_LAB: "demo", LABEL_NODE: "r1", LABEL_KIND: "router", LABEL_DIGEST: digest } },
            "State": { "Status": status, "ExitCode": 137 },
            "NetworkSettings": { "Networks": { "demo-pc1-r1": {}, "demo-r1-pc2": {} } }
        }]);
        std::fs::write(dir.join("abc.json"), json.to_string()).unwrap();
        std::fs::write(dir.join("ps"), "abc\n").unwrap();
        std::fs::write(
            dir.join("demo-r1.exec"),
            r#"[{"ifname":"lo","addr_info":[{"family":"inet","local":"127.0.0.1","prefixlen":8,"scope":"host"}]},
                {"ifname":"eth0","addr_info":[{"family":"inet","local":"10.0.1.1","prefixlen":24,"scope":"global"},
                 {"family":"inet6","local":"2001:db8:1::1","prefixlen":64,"scope":"global"},
                 {"family":"inet6","local":"fe80::1","prefixlen":64,"scope":"link"}]},
                {"ifname":"eth1","addr_info":[{"family":"inet","local":"10.0.2.9","prefixlen":24,"scope":"global"},
                 {"family":"inet6","local":"2001:db8:2::1","prefixlen":64,"scope":"global"}]}]"#
                .to_string()
                + "\n"
                + &host_lines(&demo(), "r1").join("\n"),
        )
        .unwrap();
    }

    fn put_network(dir: &Path, link: &str, subnets: &str, podman: bool) {
        let labels = serde_json::json!({ LABEL_LAB: "demo", LABEL_LINK: link, LABEL_SUBNETS: subnets });
        let mut one = serde_json::Map::new();
        let (name, key) = if podman { ("name", "labels") } else { ("Name", "Labels") };
        one.insert(name.into(), format!("demo-{link}").into());
        one.insert(key.into(), labels);
        let file = dir.join("networks.json");
        let mut all: Vec<Value> =
            std::fs::read_to_string(&file).map(|t| serde_json::from_str(&t).unwrap()).unwrap_or_default();
        all.push(one.into());
        std::fs::write(file, serde_json::to_string(&all).unwrap()).unwrap();
        let mut ids = std::fs::read_to_string(dir.join("networks")).unwrap_or_default();
        ids += &format!("{link}\n");
        std::fs::write(dir.join("networks"), ids).unwrap();
    }

    /// What `ip` and `bridge` say about a switch, as recorded but for what is not read.
    fn put_switch(dir: &Path, state: &str, vlan: u16) {
        let json = serde_json::json!([{
            "Name": "/demo-sw", "Config": { "Labels": { LABEL_LAB: "demo", LABEL_NODE: "sw", LABEL_KIND: "switch" } },
            "State": { "Status": "running" },
            "NetworkSettings": { "Networks": { "demo-a-sw": {}, "demo-sw-b": {} } }
        }]);
        std::fs::write(dir.join("abc.json"), json.to_string()).unwrap();
        std::fs::write(dir.join("ps"), "abc\n").unwrap();
        let port = |name: &str, state: &str| {
            format!(
                r#"{{"ifname":"{name}","flags":["BROADCAST","UP"],"addr_info":[],"linkinfo":{{"info_slave_kind":"bridge","info_slave_data":{{"state":"{state}"}}}}}}"#
            )
        };
        let vlans = format!(
            r#"[{{"ifname":"eth0","vlans":[{{"vlan":{vlan},"flags":["PVID","Egress Untagged"]}}]}},
            {{"ifname":"eth1","vlans":[{{"vlan":10,"vlanEnd":12}},{{"vlan":20}}]}}]"#
        );
        let said = format!("[{},{}]\n{vlans}\n", port("eth0", "forwarding"), port("eth1", state));
        std::fs::write(dir.join("demo-sw.exec"), said).unwrap();
    }

    const SWITCHED: &str = "name='demo'\n[nodes]\na={}\nsw={kind='switch'}\nb={kind='switch'}\n\
        [[links]]\nvlan=10\nsubnet='10.0.0.0/24'\nmembers=['a','sw']\n\
        [[links]]\nvlans=[20,10,11,12]\nmembers=['sw','b']";

    #[test]
    fn a_closed_port_and_one_that_is_not_ready_are_seen() {
        let dir = tempfile::tempdir().unwrap();
        let l = lab(dir.path());
        let p = plan(&SWITCHED.parse().unwrap());
        for (state, shut, young) in
            [("blocking", true, false), ("listening", false, true), ("forwarding", false, false)]
        {
            put_switch(dir.path(), state, 10);
            let seen = l.observe().unwrap();
            let want: BTreeSet<_> =
                shut.then(|| ("sw-b".to_string(), "sw".to_string())).into_iter().collect();
            assert_eq!((closed(&p, &seen), settles(&p, &seen)), (want, young), "{state}");
        }
    }

    #[test]
    fn a_vlan_changed_by_hand_is_drift() {
        let dir = tempfile::tempdir().unwrap();
        let l = lab(dir.path());
        let p = plan(&SWITCHED.parse().unwrap());
        put_switch(dir.path(), "forwarding", 10);
        let text = drift_text(&p, &l.observe().unwrap());
        assert!(!text.contains("VLAN") && !text.contains("trunk"), "in another order it is the same: {text}");
        put_switch(dir.path(), "forwarding", 20);
        let text = drift_text(&p, &l.observe().unwrap());
        assert!(text.contains("sw: eth0 is VLAN 20, the plan says VLAN 10"), "{text}");
        let said = std::fs::read_to_string(dir.path().join("demo-sw.exec")).unwrap();
        let (links, _) = said.split_once('\n').unwrap();
        std::fs::write(dir.path().join("demo-sw.exec"), format!("{links}\n[]\n")).unwrap();
        let text = drift_text(&p, &l.observe().unwrap());
        assert!(text.contains("sw: eth0 is in no VLAN, the plan says VLAN 10"), "{text}");
    }

    fn drift_text(plan: &Plan, seen: &Seen) -> String {
        drift(plan, seen).iter().map(|d| format!("{}: {}", d.what, d.message)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn what_is_there_is_read_in_either_engines_spelling() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "10.0.1.0/24", true);
        put_network(dir.path(), "r1-pc2", "10.0.2.0/24", false);
        let seen = lab(dir.path()).observe().unwrap();
        let r1 = seen.node("r1").unwrap();
        assert_eq!((r1.container.as_str(), r1.kind.as_str(), r1.is_running()), ("demo-r1", "router", true));
        let interfaces = r1.interfaces.as_ref().unwrap();
        assert_eq!(interfaces.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["eth0", "eth1"]);
        assert_eq!(interfaces[0].addresses.len(), 2, "no link-local address");
        assert_eq!(seen.networks.iter().map(|n| n.link.as_str()).collect::<Vec<_>>(), ["pc1-r1", "r1-pc2"]);
    }

    #[test]
    fn what_the_kernel_puts_in_every_node_for_a_tunnel_is_not_an_interface() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let file = dir.path().join("demo-r1.exec");
        let said = std::fs::read_to_string(&file).unwrap();
        let more = r#"[{"ifname":"gre0","flags":["NOARP"],"addr_info":[]},
            {"ifname":"sit0","flags":["NOARP","UP"],"addr_info":[]},
            {"ifname":"tunnel","flags":["NOARP"],"addr_info":[]},"#;
        std::fs::write(file, said.replacen('[', more, 1)).unwrap();
        let seen = lab(dir.path()).observe().unwrap();
        let all = seen.nodes[0].interfaces.as_ref().unwrap();
        let names: Vec<_> = all.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["sit0", "tunnel", "eth0", "eth1"], "only what nobody uses is left out");
    }

    #[test]
    fn drift_names_each_difference() {
        let dir = tempfile::tempdir().unwrap();
        let p = demo();
        put_r1(dir.path(), "running", &node_digest(p.node("r1").unwrap()));
        put_network(dir.path(), "pc1-r1", "10.99.0.0/24", true);
        let l = lab(dir.path());
        let text = drift_text(&p, &l.observe().unwrap());
        assert!(text.contains("pc1: not there"), "{text}");
        assert!(text.contains("r1: eth1 has 10.0.2.9/24, the plan says 10.0.2.1/24"), "{text}");
        assert!(text.contains("pc1-r1: made for 10.99.0.0/24"), "{text}");
        assert!(text.contains("r1-pc2: not there"), "{text}");
        assert!(
            !text.contains("image") && !text.contains("eth0") && !text.contains("r1: the topology"),
            "{text}"
        );

        put_r1(dir.path(), "exited", "old");
        let text = drift_text(&p, &l.observe().unwrap());
        assert!(text.contains("r1: exited (137)"), "{text}");
        assert!(text.contains("r1: the topology has changed since it was made"), "{text}");
    }

    #[test]
    fn who_asks_for_an_address_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let mut seen = lab(dir.path()).observe().unwrap();
        let p = plan(
            &"name='demo'\n[nodes]\ngw={kind='router',dhcp='server'}\nr1={dhcp='client'}\n\
              [[links]]\nsubnet=['10.0.1.0/24','2001:db8:1::/64']\nmembers=['gw','r1']"
                .parse()
                .unwrap(),
        );
        let mut given = |addresses: &[&str]| {
            let all = seen.nodes[0].interfaces.as_mut().unwrap();
            all.truncate(1);
            all[0].addresses = addresses.iter().map(|a| a.parse().unwrap()).collect();
            (asking(&p, &seen), settles(&p, &seen), drift_text(&p, &seen))
        };
        let (asks, settles, text) = given(&["10.0.1.2/24"]);
        assert!(asks && settles && text.contains("eth0 was not given 2001:db8:1::2/64 yet"), "{text}");
        let (asks, settles, text) = given(&["10.0.1.2/24", "2001:db8:1::2/128"]);
        assert!(!asks && !settles && !text.contains("eth0"), "{text}");
    }

    #[test]
    fn a_node_that_does_not_know_a_new_one_by_name_is_drift() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let seen = lab(dir.path()).observe().unwrap();
        assert!(!drift_text(&demo(), &seen).contains("/etc/hosts"));
        let more = plan(&DEMO.replace("pc2", "server").parse().unwrap());
        let text = drift_text(&more, &seen);
        assert!(text.contains("r1: its /etc/hosts is out of date for pc2, server"), "{text}");
    }

    #[test]
    fn up_tells_a_running_node_who_is_new_and_changes_nothing_else_in_it() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "10.0.1.0/24,2001:db8:1::/64", true);
        let more = plan(&DEMO.replace("pc2", "server").parse().unwrap());
        lab(dir.path()).up(&more).unwrap();
        let done = changes(dir.path());
        let inside: Vec<_> =
            done.iter().filter(|c| c.starts_with("exec demo-r1 ") && !c.contains("ip -j")).collect();
        assert_eq!(inside.len(), 1, "{done:#?}");
        assert!(
            inside[0].contains("> /etc/hosts") && inside[0].contains("10.0.2.2 server # lab"),
            "{inside:?}"
        );
    }

    #[test]
    fn a_node_nobody_planned_is_drift_too() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let p = plan(&"name='demo'\n[nodes]\npc1={}".parse().unwrap());
        let text = drift_text(&p, &lab(dir.path()).observe().unwrap());
        assert!(text.contains("r1: is running but not in the topology"), "{text}");
    }

    #[test]
    fn up_runs_the_rendered_steps_and_copies_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = plan(&include_str!("../../examples/ospf.toml").parse().unwrap());
        let mut l = lab(dir.path());
        l.name = "ospf".into();
        l.up(&p).unwrap();
        let done = changes(dir.path());
        let art = render(&p, crate::Flavor::Podman);
        assert_eq!(done.len(), art.steps.len());
        assert!(std::fs::read_to_string(dir.path().join("copied")).unwrap().contains("router ospf6"));
    }

    #[test]
    fn up_leaves_a_running_node_alone_and_revives_a_stopped_one() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "10.0.1.0/24,2001:db8:1::/64", true);
        let l = lab(dir.path());
        l.up(&demo()).unwrap();
        let done = changes(dir.path());
        assert!(
            !done.iter().any(|c| c.split(' ').any(|w| w == "demo-r1") && !c.contains("ip -j")),
            "{done:#?}"
        );
        assert!(!done.iter().any(|c| c.starts_with("network create") && c.ends_with("demo-pc1-r1")));
        assert!(done.iter().any(|c| c.starts_with("create --name demo-pc1")));

        put_r1(dir.path(), "exited", "x");
        std::fs::remove_file(dir.path().join("calls")).unwrap();
        l.up(&demo()).unwrap();
        let done = changes(dir.path());
        assert!(done.contains(&"start demo-r1".to_string()), "{done:#?}");
        assert!(!done.iter().any(|c| c.starts_with("create --name demo-r1")));
    }

    #[test]
    fn up_refuses_a_name_someone_else_uses_before_touching_anything() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("exists"), "demo-pc2\n").unwrap();
        let err = lab(dir.path()).up(&demo()).unwrap_err().to_string();
        assert!(err.contains("demo-pc2") && err.contains("not part of this lab"), "{err}");
        assert!(changes(dir.path()).is_empty());
    }

    #[test]
    fn up_pulls_the_project_images_that_are_missing_and_builds_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("noimage"), "").unwrap();
        std::fs::write(dir.path().join("built"), format!("{}\n", default_image(Kind::Host))).unwrap();
        lab(dir.path()).up(&demo()).unwrap();
        let done = changes(dir.path());
        let fetched: Vec<_> =
            done.iter().filter(|c| c.starts_with("pull") || c.starts_with("build")).collect();
        assert_eq!(fetched, [&format!("pull {}", default_image(Kind::Router))]);
        assert!(done[0].starts_with("pull"), "before anything is made: {done:#?}");
    }

    #[test]
    fn a_failed_pull_says_how_to_build_instead_and_makes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("noimage"), "").unwrap();
        std::fs::write(dir.path().join("nopull"), "").unwrap();
        let err = lab(dir.path()).up(&demo()).unwrap_err().to_string();
        assert!(err.contains("networking-lab build"), "{err}");
        assert!(changes(dir.path()).iter().all(|c| c.starts_with("pull")));
    }

    #[test]
    fn building_starts_with_a_missing_base_and_takes_short_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("noimage"), "").unwrap();
        let l = lab(dir.path());
        l.build("networking-lab-router:trixie").unwrap();
        let builds = changes(dir.path());
        assert_eq!(builds.len(), 2, "{builds:?}");
        assert!(builds.iter().all(|b| b.starts_with("build -t ghcr.io/")), "{builds:?}");
        assert!(l.build("router:trixie").is_err());
        assert!(
            builds[0].contains("networking-lab-base:trixie")
                && builds[1].contains("networking-lab-router:trixie")
        );
    }

    #[test]
    fn recreate_replaces_only_the_named_nodes() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        // The stub never forgets a container, so what is made again is checked by the removal
        // and by nothing else being removed.
        lab(dir.path()).recreate(&demo(), &["r1".into()]).unwrap();
        let removed: Vec<_> = changes(dir.path()).into_iter().filter(|c| c.starts_with("rm")).collect();
        assert_eq!(removed, ["rm -f demo-r1"]);
        assert!(changes(dir.path()).iter().any(|c| c.starts_with("create --name demo-r1")));
        assert!(lab(tempfile::tempdir().unwrap().path()).recreate(&demo(), &["zz".into()]).is_err());
    }

    fn removals(dir: &Path) -> Vec<String> {
        let gone = |c: &String| c.starts_with("rm ") || c.starts_with("network rm ");
        changes(dir).into_iter().filter(gone).collect()
    }

    /// demo.toml without the cable from r1 to pc2.
    fn without_a_cable() -> Plan {
        plan(
            &"name='demo'\n[nodes]\npc1={}\nr1={kind='router'}\npc2={}\n\
              [[links]]\nsubnet=['10.0.1.0/24','2001:db8:1::/64']\nmembers=['pc1','r1']"
                .parse()
                .unwrap(),
        )
    }

    #[test]
    fn prune_removes_what_the_plan_does_not_have() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "", true);
        let p = plan(&"name='demo'\n[nodes]\npc1={}".parse().unwrap());
        let l = lab(dir.path());
        assert_eq!(leftovers(&p, &l.observe().unwrap(), &[]), ["demo-r1", "demo-pc1-r1"]);
        l.up(&p).unwrap();
        assert!(removals(dir.path()).is_empty(), "nobody asked");
        l.prune(&p, &[]).unwrap();
        assert_eq!(removals(dir.path()), ["rm -f demo-r1", "network rm demo-pc1-r1"]);
    }

    #[test]
    fn prune_leaves_a_network_that_a_node_which_stays_is_on() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "r1-pc2", "", true);
        let (l, p) = (lab(dir.path()), without_a_cable());
        let seen = l.observe().unwrap();
        assert!(leftovers(&p, &seen, &[]).is_empty());
        assert!(to_recreate(&p, &seen).contains("r1"));
        l.prune(&p, &[]).unwrap();
        assert!(removals(dir.path()).is_empty());
        // Made again it is no longer on it.
        let r1 = ["r1".to_string()];
        assert_eq!(leftovers(&p, &seen, &r1), ["demo-r1-pc2"]);
        l.prune(&p, &r1).unwrap();
        assert_eq!(removals(dir.path()), ["rm -f demo-r1", "network rm demo-r1-pc2"]);
    }

    #[test]
    fn a_network_with_other_subnets_is_replaced_with_all_that_is_on_it_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "10.99.0.0/24", true);
        let l = lab(dir.path());
        assert!(to_recreate(&demo(), &l.observe().unwrap()).contains("r1"));
        for refused in [l.up(&demo()), l.recreate(&demo(), &["pc1".into()])] {
            let e = refused.unwrap_err().to_string();
            assert!(e.contains("subnets of pc1-r1 have changed") && e.contains("pc1, r1"), "{e}");
        }
        assert!(changes(dir.path()).iter().all(|c| c.starts_with("exec")), "{:?}", changes(dir.path()));
        l.recreate(&demo(), &["r1".into()]).unwrap();
        assert_eq!(removals(dir.path()), ["rm -f demo-r1", "network rm demo-pc1-r1"]);
        let made = |c: &String| c.starts_with("network create") && c.ends_with("demo-pc1-r1");
        assert!(changes(dir.path()).iter().any(made));
    }

    #[test]
    fn each_difference_says_what_mends_it() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "exited", "old");
        put_network(dir.path(), "old", "", true);
        let seen = lab(dir.path()).observe().unwrap();
        let drift = drift(&demo(), &seen);
        let mend = |what: &str, text: &str| {
            drift.iter().find(|d| d.what == what && d.message.contains(text)).map(|d| d.mend)
        };
        assert_eq!(mend("pc1", "not there"), Some(Mend::Up));
        assert_eq!(mend("r1", "exited"), Some(Mend::Up));
        assert_eq!(mend("r1", "has changed"), Some(Mend::Recreate));
        assert_eq!(mend("old", "not in the topology"), Some(Mend::Prune));
    }

    #[test]
    fn down_removes_what_carries_the_label_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        put_network(dir.path(), "pc1-r1", "", true);
        lab(dir.path()).down().unwrap();
        let done: Vec<_> = changes(dir.path()).into_iter().filter(|c| !c.starts_with("exec")).collect();
        assert_eq!(done, ["rm -f demo-r1", "network rm demo-pc1-r1"]);
        assert!(
            calls(dir.path())
                .iter()
                .any(|c| c.starts_with("ps") && c.contains(&format!("label={LABEL_LAB}=demo")))
        );
    }

    #[test]
    fn check_pings_each_shared_family_once() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["pc1", "r1", "pc2"] {
            std::fs::write(dir.path().join(format!("demo-{n}.exec")), "ok 10.0.1.1\nok 2001:db8:1::1\n")
                .unwrap();
        }
        let reach = lab(dir.path()).check(&demo(), Duration::ZERO).unwrap();
        assert_eq!(reach.len(), 12, "three nodes, two peers each, two families");
        let to = |from: &str, family| {
            reach.iter().find(|r| r.from == from && r.to == "r1" && r.family == family).unwrap()
        };
        assert!(to("pc1", Family::V4).ok && to("pc1", Family::V6).ok);
        assert!(!reach.iter().any(|r| r.to == "pc2" && r.ok));
    }

    /// What the kernel leaves of an interface that is set down: IPv4 stays, IPv6 is gone.
    fn unplug_r1_eth1(dir: &Path) {
        let file = dir.join("demo-r1.exec");
        let text = std::fs::read_to_string(&file).unwrap();
        let (up, _) = text.split_once(r#"{"ifname":"eth1""#).unwrap();
        let down = r#"{"ifname":"eth1","flags":["BROADCAST","MULTICAST"],"addr_info":[
            {"family":"inet","local":"10.0.2.1","prefixlen":24,"scope":"global"}]}]"#;
        std::fs::write(file, format!("{up}{down}")).unwrap();
    }

    #[test]
    fn an_unplugged_cable_is_seen_and_called_that() {
        let dir = tempfile::tempdir().unwrap();
        let p = demo();
        put_r1(dir.path(), "running", &node_digest(p.node("r1").unwrap()));
        unplug_r1_eth1(dir.path());
        let seen = lab(dir.path()).observe().unwrap();
        let interfaces = seen.node("r1").unwrap().interfaces.as_ref().unwrap();
        assert_eq!(interfaces.iter().map(|i| i.up).collect::<Vec<_>>(), [true, false]);
        let text = drift_text(&p, &seen);
        assert!(text.contains("r1: eth1 is unplugged from r1-pc2"), "{text}");
        assert_eq!(drift(&p, &seen).iter().filter(|d| d.mend == Mend::Plug).count(), 1);
        assert_eq!(unplugged(&p, &seen), BTreeSet::from([("r1-pc2".to_string(), "r1".to_string())]));
        assert!(!text.contains("lost its address"), "the reason is said, not what follows from it: {text}");
    }

    fn put_all(dir: &Path) {
        put_r1(dir, "running", "x");
        let one = std::fs::read_to_string(dir.join("abc.json")).unwrap();
        let one = one.trim_start_matches('[').trim_end_matches(']');
        let all: Vec<_> =
            ["pc1", "r1", "pc2"].iter().map(|n| one.replace("r1\"", &format!("{n}\""))).collect();
        std::fs::write(dir.join("abc.json"), format!("[{}]", all.join(","))).unwrap();
    }

    #[test]
    fn unplugging_pulls_every_end_or_the_named_one() {
        let dir = tempfile::tempdir().unwrap();
        put_all(dir.path());
        let l = lab(dir.path());
        l.unplug(&demo(), "r1-pc2", None).unwrap();
        l.unplug(&demo(), "pc1-r1", Some("r1")).unwrap();
        assert_eq!(
            changes(dir.path()),
            [
                "exec demo-r1 ip link set eth1 down",
                "exec demo-pc2 ip link set eth0 down",
                "exec demo-r1 ip link set eth0 down",
            ]
        );
        for (link, node, says) in
            [("zz", None, "no link called zz"), ("pc1-r1", Some("pc2"), "not on pc1-r1")]
        {
            let err = l.unplug(&demo(), link, node).unwrap_err().to_string();
            assert!(err.contains(says), "{err}");
        }
    }

    #[test]
    fn plugging_in_brings_back_what_went_with_the_cable() {
        let dir = tempfile::tempdir().unwrap();
        put_all(dir.path());
        lab(dir.path()).plug(&demo(), "r1-pc2", Some("pc2")).unwrap();
        assert_eq!(
            changes(dir.path()),
            [
                "exec demo-pc2 ip link set eth0 up",
                "exec demo-pc2 ip addr replace 10.0.2.2/24 dev eth0",
                "exec demo-pc2 ip addr replace 2001:db8:2::2/64 dev eth0",
                "exec demo-pc2 ip -4 route replace default via 10.0.2.1",
                "exec demo-pc2 ip -6 route replace default via 2001:db8:2::1",
            ]
        );
    }

    #[test]
    fn only_running_nodes_have_a_cable_to_pull() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let l = lab(dir.path());
        l.unplug(&demo(), "pc1-r1", None).unwrap();
        assert_eq!(changes(dir.path()), ["exec demo-r1 ip link set eth0 down"]);
        let err = l.unplug(&demo(), "pc1-r1", Some("pc1")).unwrap_err().to_string();
        assert!(err.contains("pc1 is not running"), "{err}");
    }

    #[test]
    fn a_path_is_traced_over_each_shared_family() {
        let dir = tempfile::tempdir().unwrap();
        put_all(dir.path());
        std::fs::write(dir.path().join("demo-pc1.trace"), "to\n 1  10.0.1.1  0.1 ms\n 2  10.0.2.2  0.2 ms\n")
            .unwrap();
        let l = lab(dir.path());
        let paths = l.path(&demo(), "pc1", "pc2").unwrap();
        assert_eq!(paths.iter().map(|p| p.family).collect::<Vec<_>>(), Family::ALL);
        assert!(paths[0].reached && !paths[1].reached, "{paths:?}");
        assert!(l.path(&demo(), "pc1", "zz").unwrap_err().to_string().contains("no node called zz"));
        assert!(l.path(&demo(), "pc1", "pc1").is_err());

        std::fs::write(dir.path().join("stopped"), "demo-pc1\n").unwrap();
        let err = l.path(&demo(), "pc1", "pc2").unwrap_err().to_string();
        assert!(err.contains("cannot look from pc1"), "{err}");
    }

    #[test]
    fn events_are_read_in_either_engines_spelling() {
        let podman = format!(
            r#"{{"Name":"demo-r1","Status":"died","Type":"container","Attributes":{{"{LABEL_NODE}":"r1"}}}}"#
        );
        let docker = format!(
            r#"{{"status":"die","Action":"die","Type":"container","Actor":{{"Attributes":{{"{LABEL_NODE}":"r1"}}}}}}"#
        );
        assert_eq!(parse_event(&podman), Some(Event { node: "r1".into(), action: "died".into() }));
        assert_eq!(parse_event(&docker), Some(Event { node: "r1".into(), action: "die".into() }));
        let ours = docker.replace("die", "exec_start: ip -j addr");
        assert_eq!(parse_event(&ours), None, "asking a node something is not news");
        assert_eq!(parse_event(&podman.replace("died", "exec_died")), None);
        assert_eq!(parse_event("nonsense"), None);
    }

    #[test]
    fn watch_delivers_events_and_stops_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let line = format!(r#"{{"Name":"demo-r1","Status":"start","Attributes":{{"{LABEL_NODE}":"r1"}}}}"#);
        std::fs::write(dir.path().join("events"), format!("{line}\n")).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let start = Instant::now();
        let watch = lab(dir.path()).watch(move |e| send.send(e).unwrap()).unwrap();
        assert_eq!(receive.recv_timeout(Duration::from_secs(5)).unwrap().action, "start");
        drop(watch);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn packets_are_seen_in_the_nodes_that_run_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let l = lab(dir.path());
        let err = l.packets(&demo(), |_| {}).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("cannot look into r1"), "{err}");
        let lines = |i: &str| {
            format!(
                "{i}:in address 02:00:00:00:00:01\n{i}:in listening on {i}\n{i}:out listening on {i}\n\
                 {i}:in 1.000002 x, length 3:\n{i}:in \t0x0000:  0102 03\n"
            )
        };
        std::fs::write(dir.path().join("-i.exec"), lines("eth0") + &lines("eth1")).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let capture = l.packets(&demo(), move |f| send.send(f).unwrap()).unwrap();
        let next = || receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let frame = std::iter::repeat_with(next).find(|f| !f.bytes.is_empty()).unwrap();
        assert_eq!(
            (frame.node.as_str(), frame.link.as_str(), frame.at),
            ("r1", "r1-pc2", 1_000_002),
            "r1 did not listen everywhere before that"
        );
        drop(capture);
        put_r1(dir.path(), "exited", "x");
        let err = l.packets(&demo(), |_| {}).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("no node of demo is running"), "{err}");
    }

    #[test]
    fn a_terminal_on_a_router_is_vtysh() {
        let dir = tempfile::tempdir().unwrap();
        put_r1(dir.path(), "running", "x");
        let l = lab(dir.path());
        assert_eq!(l.exec_command("r1", &[], true).unwrap()[1..], ["exec", "-it", "demo-r1", "vtysh"]);
        let asked = l.exec_command("r1", &["ip".into(), "a".into()], false).unwrap();
        assert_eq!(asked[1..], ["exec", "-i", "demo-r1", "ip", "a"]);
        assert!(l.exec_command("zz", &[], true).unwrap_err().to_string().contains("no node called zz"));
        assert_eq!(l.logs_command("r1", true).unwrap()[1..], ["logs", "-f", "demo-r1"]);
    }
}

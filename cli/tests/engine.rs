// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Real labs on a real engine. Without `NETWORKING_LAB_TEST_ENGINE` these pass without doing
//! anything:
//!
//!     NETWORKING_LAB_TEST_ENGINE=podman cargo test --test engine -- --nocapture
//!
//! Every test has a lab and subnets of its own, so they run at the same time. With docker the
//! subnets move, because podman refuses a subnet that docker has in use on the same machine.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_networking-lab");

fn engine() -> Option<String> {
    let engine = std::env::var("NETWORKING_LAB_TEST_ENGINE").ok().filter(|e| !e.is_empty());
    if engine.is_none() {
        eprintln!("skipped: NETWORKING_LAB_TEST_ENGINE is not set");
    }
    engine
}

fn example(name: &str, engine: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples").join(name);
    let text = std::fs::read_to_string(path).unwrap();
    if engine != "docker" {
        return text;
    }
    // In a topology only the first number, as 10.90.10.0 has another.
    let text = if name.ends_with(".toml") {
        text.replace("\"10.", "\"10.1").replace(" 10.", " 10.1")
    } else {
        text.replace("10.", "10.1")
    };
    text.replace("2001:db8", "2001:db9")
}

struct Lab {
    engine: String,
    file: PathBuf,
    dir: tempfile::TempDir,
}

impl Lab {
    /// The topology is renamed so that a test cannot touch a lab someone is using.
    fn new(engine: &str, example_name: &str) -> Lab {
        let dir = tempfile::tempdir().unwrap();
        let text = match example_name {
            // demo.toml has a test already, and every lab has its own subnets.
            "leftovers" => example("demo.toml", engine)
                .replace("\"demo\"", "\"leftovers\"")
                .replace("0.1.0/24", "97.1.0/24")
                .replace("0.2.0/24", "97.2.0/24")
                .replace(":1::/", ":971::/")
                .replace(":2::/", ":972::/"),
            name => example(&format!("{name}.toml"), engine),
        };
        let text =
            text.replace(&format!("name = \"{example_name}\""), &format!("name = \"test-{example_name}\""));
        assert!(text.contains("\"test-"));
        let file = dir.path().join("lab.toml");
        std::fs::write(&file, text).unwrap();
        let lab = Lab { engine: engine.into(), file, dir };
        lab.raw(&["down", lab.path(), "--yes"]);
        lab
    }
    fn path(&self) -> &str {
        self.file.to_str().unwrap()
    }
    fn raw(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .args(["--engine", &self.engine])
            .args(args)
            .env("XDG_STATE_HOME", self.dir.path())
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{args:?}\n{text}\n{}", String::from_utf8_lossy(&out.stderr));
        text
    }
    fn exec(&self, node: &str, command: &[&str]) -> Output {
        self.raw(&[&["exec", self.path(), node], command].concat())
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.raw(&["down", self.path(), "--yes"]);
    }
}

#[test]
fn the_sample_script_runs_a_whole_lab() {
    let Some(engine) = engine() else { return };
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("sample.sh");
    // A name and subnets of its own, or it would take over the sample someone is looking at.
    let text = example("sample.sh", &engine);
    let text = text.replace("--lab sample", "--lab test-sample").replace("stop sample-", "stop test-sample-");
    assert_eq!(text.matches("test-sample").count(), 2);
    let text = text.replace("50.", "51.").replace("2001:db8:5", "2001:db8:a5");
    std::fs::write(&script, text).unwrap();
    let out = Command::new("bash")
        .arg(&script)
        .arg(dir.path())
        .env("NETWORKING_LAB", BIN)
        .env("ENGINE", &engine)
        .env("XDG_STATE_HOME", dir.path())
        .output()
        .unwrap();
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
}

#[test]
fn ipv4_crosses_a_core_that_has_none() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "ipv6-core");
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path()]);
    lab.ok(&["exec", lab.path(), "pc1", "ping", "-4", "-c1", "-W2", "srv"]);
    lab.ok(&["exec", lab.path(), "pc1", "ping", "-6", "-c1", "-W2", "srv"]);
    for (family, separator) in [("-4", '.'), ("-6", ':')] {
        let curl = ["curl", family, "-sSm5", "--retry", "3", "--retry-connrefused", "http://srv/x"];
        let page = lab.ok(&[&["exec", lab.path(), "pc1"], &curl[..]].concat());
        let asked = page
            .strip_prefix("This is srv. You are ")
            .and_then(|p| p.strip_suffix(", and asked for srv/x.\n"));
        assert!(asked.is_some_and(|a| a.contains(separator)), "{page}");
    }
    let core = lab.ok(&["exec", lab.path(), "r1", "ip", "-4", "addr", "show", "dev", "eth1"]);
    assert!(!core.contains("inet "), "the core has an IPv4 address: {core}");
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));
}

#[test]
fn a_lab_is_closed_and_a_script_run_by_hand_is_adopted() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "demo");
    lab.ok(&["build", "networking-lab-router:trixie"]);
    let script = lab.ok(&["render", lab.path()]);
    let ran = Command::new("sh").arg("-c").arg(script).output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));
    lab.ok(&["check", lab.path()]);
    for outside in ["1.1.1.1", "2606:4700:4700::1111"] {
        assert!(!lab.exec("pc1", &["ping", "-c1", "-W1", outside]).status.success(), "{outside} answered");
    }

    // An edit to a running lab: `up` reports it, and `--recreate` applies it.
    lab.ok(&["set", lab.path(), "pc1", "--ip", "ipv6"]);
    let up = lab.raw(&["up", lab.path()]);
    assert!(String::from_utf8_lossy(&up.stderr).contains("pc1: the topology has changed"));
    lab.ok(&["up", lab.path(), "--recreate", "pc1", "--yes"]);
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));
    lab.ok(&["check", lab.path()]);

    // Its neighbours still know a node that was made again. With another MAC address they would
    // send to the old one for most of a minute.
    lab.ok(&["up", lab.path(), "--recreate", "r1", "--yes"]);
    let start = Instant::now();
    while ways(&lab, "pc1", "pc2") != ["r1 pc2"] {
        assert!(start.elapsed().as_secs() < 10, "{:?}", ways(&lab, "pc1", "pc2"));
    }
}

#[test]
fn what_was_taken_out_of_the_topology_leaves_the_lab_too() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "leftovers");
    let up = |more: &[&str]| {
        let out = lab.raw(&[&["up", lab.path()], more].concat());
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    lab.ok(&["up", lab.path()]);
    lab.ok(&["remove", lab.path(), "pc2"]);

    // `up` removes nothing, and says what would.
    let (_, said) = up(&[]);
    assert!(said.contains("pc2: is running but not in the topology"), "{said}");
    assert!(said.contains("lab.toml --recreate r1 --prune"), "{said}");
    let (went, said) = up(&["--prune"]);
    assert!(!went && said.contains("--yes"), "{said}");
    let (went, said) = up(&["--recreate", "r1", "--prune", "--yes"]);
    assert!(went, "{said}");
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));

    // A network is only made again with everyone who is on it, and otherwise nothing is touched.
    let n = if engine == "docker" {
        ["10.197.3.0/24", "2001:db9:973::/64"]
    } else {
        ["10.97.3.0/24", "2001:db8:973::/64"]
    };
    lab.ok(&["set-link", lab.path(), "pc1-r1", "--subnet", n[0], "--subnet", n[1]]);
    let (went, said) = up(&["--recreate", "r1", "--yes"]);
    assert!(!went && said.contains("pc1, r1"), "{said}");
    assert!(lab.exec("r1", &["true"]).status.success(), "r1 is still there");
    let (_, said) = up(&[]);
    assert!(said.contains("lab.toml --recreate pc1 r1\n"), "{said}");
    let (went, said) = up(&["--recreate", "pc1", "r1", "--yes"]);
    assert!(went, "{said}");
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));
    lab.ok(&["check", lab.path(), "--wait", "10"]);
}

#[test]
fn an_external_link_leads_out() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "internet");
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path()]);
    // Over TCP: many hosts, CI runners among them, drop pings to the internet.
    let out = lab.exec("pc1", &["curl", "-4sS", "-m", "15", "-o", "/dev/null", "http://1.1.1.1"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// The nodes on the way over each IP version, or the reason it ends.
fn ways(lab: &Lab, from: &str, to: &str) -> Vec<String> {
    let out = lab.raw(&["--format", "json", "path", lab.path(), from, to]);
    let paths: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    let way = |p: &serde_json::Value| match p["reason"].as_str() {
        Some(reason) => reason.split(" to ").next().unwrap().to_string(),
        None => {
            let nodes = p["hops"].as_array().unwrap().iter();
            nodes.map(|h| h["node"].as_str().unwrap_or("?")).collect::<Vec<_>>().join(" ")
        }
    };
    paths.as_array().unwrap().iter().map(way).collect()
}

/// Waits until packets go this way over both IP versions.
fn until(lab: &Lab, from: &str, to: &str, way: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let now = ways(lab, from, to);
        if now == [way; 2] {
            return;
        }
        if Instant::now() >= end {
            panic!("{way}: {now:?}\n{}", views(lab, &format!("{from} {way} {}", now.join(" "))));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// What the nodes named here know. A way that is wrong once in many runs is gone when someone looks.
fn views(lab: &Lab, names: &str) -> String {
    // Not every node has vtysh, or runs all that it is asked about.
    let look = "ip address; ip neigh; ip route; ip -6 route; \
        vtysh -c 'show vrrp' 2>&1; vtysh -c 'show ip ospf neighbor' 2>&1; cat /var/log/frr/vrrpd.log 2>&1; true";
    let names: std::collections::BTreeSet<_> = names.split_whitespace().collect();
    let view = |name: &&str| {
        let out = lab.exec(name, &["sh", "-c", look]);
        // `now` may hold a sentence instead of a way, and not every word of it is a node.
        out.status.success().then(|| format!("== {name}\n{}", String::from_utf8_lossy(&out.stdout)))
    };
    names.iter().filter_map(view).collect()
}

/// The senders on the way of each packet that a command sets off, and what the packet is.
fn travels(lab: &Lab, command: &[&str]) -> Vec<String> {
    let out = lab.ok(&[&["--format", "json", "packets", lab.path()], command].concat());
    let journeys = out.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap());
    journeys
        .map(|j| {
            let from = j["hops"].as_array().unwrap().iter().map(|h| h["from"].as_str().unwrap_or("outside"));
            format!("{}: {}", from.collect::<Vec<_>>().join(" "), j["title"].as_str().unwrap())
        })
        .collect()
}

#[test]
fn a_ring_survives_a_pulled_cable_and_uses_it_again() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "ring");
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    // Routes keep changing for a moment after everyone is reached, and each way for itself.
    until(&lab, "pc1", "srv", "r1 r3 srv");
    until(&lab, "srv", "pc1", "r3 r1 pc1");
    for family in ["-4", "-6"] {
        let seen = travels(&lab, &["pc1", "curl", family, "-sSm5", "http://srv/"]);
        for want in [
            "pc1 r1 r3: TCP SYN",
            "srv r3 r1: TCP SYN ACK",
            "pc1 r1 r3: HTTP GET /",
            "srv r3 r1: HTTP 200 OK",
        ] {
            assert!(seen.iter().any(|s| s == want), "{want} is not in {seen:#?}");
        }
    }
    let curl = ["curl", "-6", "-sSkm5"];
    for (ask, wants) in [
        (["--http2-prior-knowledge", "http://srv/"], ["pc1 r1 r3: HTTP/2 GET /", "srv r3 r1: HTTP/2 200 OK"]),
        (["--http3-only", "https://srv/"], ["pc1 r1 r3: QUIC Initial", "srv r3 r1: QUIC data"]),
    ] {
        let seen = travels(&lab, &[&["pc1"], &curl[..], &ask].concat());
        assert!(wants.iter().all(|w| seen.iter().any(|s| s == w)), "{wants:?} are not in {seen:#?}");
        assert!(!seen.iter().any(|s| s.contains("TCP")) || ask[0].contains("http2"), "{seen:#?}");
    }
    let page =
        [&["packets", lab.path(), "pc1"], &curl[..], &["--http2-prior-knowledge", "https://srv/"]].concat();
    let text = lab.ok(&page);
    assert!(text.contains("HTTP/2 · TLS · TCP") && text.contains("2 round trips"), "{text}");

    let text = lab.ok(&["packets", lab.path(), "pc1", "bash", "-c", "sleep 2; ping -c1 srv"]);
    assert!(text.trim_start().starts_with("0.000 ms"), "hidden greetings do not start the clock: {text}");
    // It ends when nobody reads it any more. On Ubuntu with podman that takes one more packet each
    // way, as AppArmor lets nobody stop it.
    lab.ok(&["exec", lab.path(), "pc1", "ping", "-c1", "r1"]);
    let start = Instant::now();
    while !lab.exec("r1", &["pgrep", "tcpdump"]).stdout.is_empty() {
        let all = || lab.ok(&["exec", lab.path(), "r1", "ps", "-eo", "stat,pid,ppid,args"]);
        assert!(start.elapsed().as_secs() < 10, "tcpdump outlives the command that wanted it:\n{}", all());
    }

    lab.ok(&["unplug", lab.path(), "r1-r3"]);
    until(&lab, "pc1", "srv", "r1 r2 r3 srv");
    until(&lab, "srv", "pc1", "r3 r2 r1 pc1");
    let seen = travels(&lab, &["pc1", "ping", "-4", "-c1", "-W2", "srv"]);
    assert!(seen.contains(&"pc1 r1 r2 r3: ICMP echo request".to_string()), "{seen:#?}");
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("r3: eth1 is unplugged from r1-r3"), "{status}");
    lab.ok(&["unplug", lab.path(), "pc1-r1", "pc1"]);
    until(&lab, "pc1", "srv", "pc1 has no route");

    lab.ok(&["plug", lab.path(), "pc1-r1"]);
    lab.ok(&["plug", lab.path(), "r1-r3"]);
    until(&lab, "pc1", "srv", "r1 r3 srv");
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("Matches the topology"), "{status}");
}

/// Two switches with two cables between them, two VLANs, and a router with a leg in each.
#[test]
fn switches_keep_vlans_apart_and_survive_a_cut_cable() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "vlans");
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("Matches the topology") && status.contains("eth1 (blocking)"), "{status}");
    assert_eq!(ways(&lab, "staff1", "staff2"), ["sw1 sw2 staff2"; 2]);
    assert_eq!(ways(&lab, "staff1", "guest1"), ["sw1 r1 sw1 guest1"; 2]);

    // Who has not been heard of is asked for by everyone in the VLAN, and by nobody else.
    let ask = "ip neigh flush all; ping -4 -c1 -W2 staff2";
    let seen = lab.ok(&["packets", lab.path(), "staff1", "sh", "-c", ask]);
    let seen: String =
        seen.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ") + "\n").collect();
    assert!(seen.contains("staff1 → sw1 → sw2, r1 → staff2 ARP who has"), "{seen}");
    assert!(seen.contains("staff1 → sw1 → sw2 → staff2 ICMP echo request"), "{seen}");
    let layers = lab.ok(&["packets", lab.path(), "--layers", "staff1", "ping", "-6", "-c1", "guest1"]);
    assert!(layers.contains("VLAN 20, was 10"), "the router moves it from one VLAN to the other: {layers}");
    let tree = lab.ok(&["packets", lab.path(), "--all", "staff1", "sleep", "3"]);
    assert!(tree.contains("STP I am the root"), "{tree}");

    // The spare cable takes over, which takes the protocol some seconds.
    lab.ok(&["unplug", lab.path(), "uplink1"]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    lab.ok(&["plug", lab.path(), "uplink1"]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    assert!(lab.ok(&["status", lab.path()]).contains("Matches the topology"));

    lab.exec("sw1", &["bridge", "vlan", "del", "dev", "eth3", "vid", "10"]);
    let path = lab.ok(&["status", lab.path()]);
    assert!(path.contains("sw1: eth3 is in no VLAN, the plan says VLAN 10"), "{path}");
}

/// Hosts that are given their addresses, and commands of the user's own.
#[test]
fn hosts_ask_for_their_addresses_and_keep_them() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "dhcp");
    lab.ok(&[
        "set",
        lab.path(),
        "pc2",
        "--run",
        "ip address show eth0 scope global > /early; echo done > /mine",
    ]);
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("Matches the topology"), "{status}");
    assert!(String::from_utf8_lossy(&lab.exec("pc2", &["cat", "/mine"]).stdout).contains("done"));
    // The router is asked for a name that only it knows once the host's own list is gone.
    let dns = "echo > /etc/hosts; ping -4 -c1 -W2 phone && ping -6 -c1 -W2 phone";
    let out = lab.exec("pc1", &["sh", "-c", dns]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let again = "dhcpcd -k eth0; sleep 1; dhcpcd -q -w eth0";
    let seen = lab.ok(&["packets", lab.path(), "pc1", "sh", "-c", again]);
    for says in ["DHCP DISCOVER", "DHCP OFFER", "DHCP REQUEST", "DHCP ACK", "DHCPv6 SOLICIT", "DHCPv6 REPLY"]
    {
        assert!(seen.contains(says), "{says} is not in\n{seen}");
    }

    // A cable out and in again: it asks anew.
    lab.ok(&["unplug", lab.path(), "sw1-phone", "phone"]);
    lab.ok(&["plug", lab.path(), "sw1-phone", "phone"]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
}

/// Two routers share an address. The host that sends to it does not notice which one has it.
#[test]
fn a_second_gateway_takes_over() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "two-gateways");
    // It says there why it does not take part. Ubuntu lets it write nowhere else.
    let text = std::fs::read_to_string(&lab.file).unwrap();
    let logged =
        text.replace("vrrpd -d ", "vrrpd -d --log file:/var/log/frr/vrrpd.log --log-level debugging ");
    assert_ne!(text, logged);
    std::fs::write(&lab.file, logged).unwrap();
    lab.ok(&["up", lab.path()]);
    lab.ok(&["check", lab.path(), "--wait", "40"]);
    until(&lab, "pc", "web", "r1 r3 web");
    // Both have the shared address, so neither may look for duplicates: one that finds the other has no
    // address to send from, cannot say that it leads, and then both do.
    for router in ["r1", "r2"] {
        for carrier in ["vrrp4", "vrrp6"] {
            let addresses =
                lab.ok(&["exec", lab.path(), router, "ip", "-6", "-o", "address", "show", carrier]);
            assert!(addresses.lines().all(|l| l.contains(" nodad")), "{router}: {addresses}");
        }
    }
    // One leads, for both IP versions. Packets may go the right way before that is settled.
    let states = |router| {
        let vrrp = lab.ok(&["exec", lab.path(), router, "vtysh", "-c", "show vrrp"]);
        let lines = vrrp.lines().filter(|l| l.trim_start().starts_with("Status"));
        lines.filter_map(|l| l.split_whitespace().last()).map(String::from).collect::<Vec<_>>()
    };
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let now = (states("r1"), states("r2"));
        if now.0 == ["Master"; 2] && now.1 == ["Backup"; 2] {
            break;
        }
        assert!(Instant::now() < end, "{now:?}\n{}", views(&lab, "pc r1 r2"));
        std::thread::sleep(Duration::from_secs(1));
    }
    // By the shared MAC address, and not by the router's own.
    let known = lab.exec("pc", &["ip", "neigh"]).stdout;
    let known = String::from_utf8_lossy(&known);
    assert!(known.contains("00:00:5e:00:01:0a") && known.contains("00:00:5e:00:02:0a"), "{known}");
    lab.ok(&["unplug", lab.path(), "office", "r1"]);
    until(&lab, "pc", "web", "r2 r3 web");
}

#[test]
fn a_firewall_lets_through_what_its_rules_say() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "firewall");
    lab.ok(&["up", lab.path()]);
    for v in ["-4", "-6"] {
        let web = |from, url: &str| {
            let out = lab.exec(from, &["curl", v, "-sS", "-m2", "--retry", "3", "--retry-connrefused", url]);
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        assert!(web("pc", "http://web/").0 && web("guest", "http://site/").0);
        assert!(!lab.exec("guest", &["ping", v, "-c1", "-W1", "site"]).status.success(), "only the web");
        assert!(!lab.exec("site", &["ping", v, "-c1", "-W1", "pc"]).status.success(), "nobody asked");
        let (_, says) = web("pc", "http://site/");
        // IPv4 comes from the router's address, IPv6 from its own.
        assert_eq!(says.contains("93.9.1,"), v == "-4", "{says}");
    }
}

/// Everything at once: two VLANs, addresses handed out, a server room, a DMZ, and one way out.
#[test]
fn a_small_company_works_and_keeps_its_secrets() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "company");
    lab.ok(&["up", lab.path()]);
    until(&lab, "pc1", "site", "sw2 sw1 edge isp site");
    until(&lab, "pc2", "wiki", "sw2 sw1 edge sw1 wiki");
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("Matches the topology"), "{status}");

    // Every node tries everything at once, and says what worked.
    let works = |from: &str, tries: &[String]| {
        let all: String = tries.iter().map(|t| format!("({t} >/dev/null 2>&1 && echo '{t}') & ")).collect();
        let out = lab.exec(from, &["sh", "-c", &format!("{all} wait")]);
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        tries.iter().map(|t| out.lines().any(|l| l == t)).collect::<Vec<_>>()
    };
    let get = |v: &str, to: &str| format!("curl {v} -sS -m3 --retry 3 --retry-connrefused http://{to}/");
    let both = |to: &str| ["-4", "-6"].map(|v| get(v, to));
    for (from, to) in [("pc1", "wiki"), ("pc1", "web"), ("pc2", "site"), ("wiki", "site")] {
        assert_eq!(works(from, &both(to)), [true; 2], "{from} should get the page of {to}");
    }
    // The company's IPv4 addresses mean nothing outside. Its router has one that does.
    let public = if engine == "docker" { "10.194.90.1" } else { "10.94.90.1" };
    assert_eq!(works("site", &[get("-4", public), get("-6", "web")]), [true; 2]);

    // Whoever breaks into web is not in the company yet.
    let knock = |to: &str| {
        ["-4", "-6"]
            .iter()
            .flat_map(|v| [format!("curl {v} -sS -m2 http://{to}/"), format!("ping {v} -c1 -W2 {to}")])
            .collect::<Vec<_>>()
    };
    for (from, to) in [("web", ["wiki", "pc1"]), ("site", ["wiki", "pc1"]), ("wiki", ["web", "pc1"])] {
        let tries = to.map(knock).concat();
        assert_eq!(works(from, &tries), [false; 8], "{from}: {tries:?}");
    }
    // The router answers the office's questions, and nobody else's.
    for (from, answered) in [("pc1", true), ("web", false), ("isp", false)] {
        assert_eq!(works(from, &["nc -zw2 edge 53".to_string()]), [answered], "{from}");
    }
}

#[test]
fn two_sites_meet_in_a_tunnel_over_a_provider_who_knows_neither() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "two-sites");
    lab.ok(&["up", lab.path()]);
    // The provider carries every packet and is not on the way.
    until(&lab, "pc", "web", "r1 gw1 gw2 r2 web");
    let status = lab.ok(&["status", lab.path()]);
    assert!(status.contains("Matches the topology") && !status.contains("gre0"), "{status}");
    let page = |ip: &str| lab.exec("pc", &["curl", ip, "-sS", "-m3", "http://web/"]).status.success();
    assert!(page("-4") && page("-6"));
    for ip in ["-4", "-6"] {
        assert!(!lab.exec("isp", &["ping", ip, "-c1", "-W1", "web"]).status.success(), "isp knows the way");
    }

    // Without the tunnel the gateways still reach each other, and the sites do not.
    assert!(lab.exec("gw1", &["ip", "link", "set", "tunnel", "down"]).status.success());
    assert!(!page("-4") && !page("-6"));
    let far = if engine == "docker" { "10.193.82.1" } else { "10.93.82.1" };
    assert!(lab.exec("gw1", &["ping", "-c1", "-W2", far]).status.success());
}

#[test]
fn rip_is_believed_when_ospf_has_nothing_to_say() {
    let Some(engine) = engine() else { return };
    let lab = Lab::new(&engine, "two-protocols");
    lab.ok(&["up", lab.path()]);
    until(&lab, "pc", "web", "r1 r2 r4 web");
    let routes = lab.exec("r1", &["vtysh", "-c", "show ip route rip"]).stdout;
    let routes = String::from_utf8_lossy(&routes);
    assert!(routes.contains("[120/"), "it knows the other way as well: {routes}");
    lab.ok(&["unplug", lab.path(), "r1-r2"]);
    until(&lab, "pc", "web", "r1 r3 r4 web");
}

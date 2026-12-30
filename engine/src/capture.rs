// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sees the frames on every cable: tcpdump in each node, read as they come.
//!
//! Each node is asked once for all its interfaces. What it prints is tcpdump's own text, so the
//! same command typed by hand shows the same.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use networking_lab_core::{Frame, Kind, PlanInterface, PlanNode};

use crate::engine::EngineError;

/// Enough for the headers and the beginning of a web page.
const KEPT: usize = 600;

/// Until tcpdump listens everywhere.
const READY: Duration = Duration::from_secs(15);

/// Looks until it is dropped.
pub struct Capture {
    children: Vec<(Child, Option<ChildStdin>)>,
}

impl Capture {
    /// Whether a node it looked into has gone or was made again.
    pub fn is_broken(&mut self) -> bool {
        self.children.iter_mut().any(|(child, _)| !matches!(child.try_wait(), Ok(None)))
    }

    /// Blocks until no node is looked into any more.
    pub fn wait(&mut self) {
        for (child, _) in &mut self.children {
            // `Child::wait` would close its input, which ends it.
            while matches!(child.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // The script in the node ends with its input, even when only the engine's client dies.
        self.children.iter_mut().for_each(|(_, input)| drop(input.take()));
        for (child, _) in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What runs in a node. Every line it prints starts with the interface it is about. tcpdump ends
/// where a cable is pulled, so it is started again until the cable is back.
///
/// In the end all of it is told to stop. Ubuntu's AppArmor profile for tcpdump refuses that in a
/// container of podman. There it waits for one more packet, finds that nobody reads, and ends.
pub fn script(node: &PlanNode) -> String {
    // What a leg in a VLAN sees is on its cable too, with the tag.
    let names = cables(node).map(|i| i.name.as_str()).collect::<Vec<_>>().join(" ");
    let ways = ways(node.kind).join(" ");
    format!(
        "command -v tcpdump > /dev/null || {{ echo 'has no tcpdump' >&2; exit 1; }}
for i in {names}; do for way in {ways}; do
  echo \"$i:$way address $(cat /sys/class/net/$i/address)\"
  ip -br link show type macvlan | while read -r name _ mac _; do
    [ \"${{name#*@}}\" = $i ] && echo \"$i:$way shares $mac\"
  done
  while :; do tcpdump -p -l -nn -tt -e -xx -s {KEPT} -Q $way -i $i 2>&1; sleep 0.5; done | sed -u \"s/^/$i:$way /\" &
done; done
cat > /dev/null
kill 0"
    )
}

/// A switch passes on what others sent, and routers may share a MAC address. There only the
/// kernel can say which way a frame went.
fn ways(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Switch | Kind::Router => &["in", "out"],
        _ => &["inout"],
    }
}

fn cables(node: &PlanNode) -> impl Iterator<Item = &PlanInterface> {
    node.interfaces.iter().filter(|i| i.tag.is_none())
}

/// Starts looking into nodes, given with the command that runs [`script`] there, and returns
/// once all of them are.
pub fn start(
    nodes: Vec<(PlanNode, Command)>,
    tell: impl Fn(Frame) + Clone + Send + 'static,
) -> Result<Capture, EngineError> {
    let (ready, listening) = mpsc::channel();
    let mut capture = Capture { children: Vec::new() };
    let count = nodes.len();
    // Until all listen, a packet would seem to come from nowhere.
    let deaf = Arc::new(AtomicUsize::new(count));
    for (node, mut command) in nodes {
        let failed = |e: std::io::Error| EngineError(format!("cannot look into {}: {e}", node.name));
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let input = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        let trouble = child.stderr.take().expect("piped");
        capture.children.push((child, input));
        let (tell, ready, deaf) = (tell.clone(), ready.clone(), deaf.clone());
        thread::spawn(move || {
            let mut reader = Reader::new(&node);
            for line in lines.map_while(|l| l.ok()) {
                if let Some(frame) = reader.line(&line)
                    && (frame.bytes.is_empty() || deaf.load(Ordering::Relaxed) == 0)
                {
                    tell(frame);
                }
                if reader.just_ready() {
                    deaf.fetch_sub(1, Ordering::Relaxed);
                    let _ = ready.send(Ok(()));
                }
            }
            if !reader.told {
                let why = std::io::read_to_string(trouble).unwrap_or_default();
                let why = why.lines().last().unwrap_or("it stopped at once").to_string();
                let _ = ready.send(Err(EngineError(format!("cannot look into {}: {why}", node.name))));
            }
        });
    }
    let end = Instant::now() + READY;
    for _ in 0..count {
        let left = end.saturating_duration_since(Instant::now());
        listening
            .recv_timeout(left)
            .map_err(|_| EngineError("the nodes take too long to start looking".into()))??;
    }
    Ok(capture)
}

#[derive(Default)]
struct Interface {
    link: String,
    mac: [u8; 6],
    /// Those that more than one router has, for an address they share.
    shares: Vec<[u8; 6]>,
    sent: Option<bool>,
    listens: bool,
    /// When the frame being read came by, and how long it was.
    at: u64,
    length: usize,
    bytes: Vec<u8>,
}

impl Interface {
    /// What was read so far. Before the first frame that is only who it is.
    fn frame(&mut self, node: &str, switch: bool) -> Frame {
        let bytes = std::mem::take(&mut self.bytes);
        let has = |mac: &&[u8; 6]| bytes.get(..6) == Some(*mac) || bytes.get(6..12) == Some(*mac);
        Frame {
            node: node.into(),
            link: self.link.clone(),
            mac: self.shares.iter().find(has).copied().unwrap_or(self.mac),
            sent: self.sent,
            switch,
            at: std::mem::take(&mut self.at),
            length: std::mem::take(&mut self.length),
            bytes,
        }
    }
}

fn mac(text: &str) -> Option<[u8; 6]> {
    let bytes: Option<Vec<u8>> = text.trim().split(':').map(|b| u8::from_str_radix(b, 16).ok()).collect();
    bytes?.try_into().ok()
}

/// Puts frames together from the lines of one node, in which those of its interfaces mix.
struct Reader {
    node: String,
    switch: bool,
    interfaces: HashMap<String, Interface>,
    told: bool,
}

impl Reader {
    fn new(node: &PlanNode) -> Reader {
        let interfaces = cables(node).flat_map(|i| {
            ways(node.kind).iter().map(|way| {
                let sent = (*way != "inout").then_some(*way == "out");
                let interface = Interface { link: i.link.clone(), sent, ..Interface::default() };
                (format!("{}:{way}", i.name), interface)
            })
        });
        Reader {
            node: node.name.clone(),
            switch: node.kind == Kind::Switch,
            interfaces: interfaces.collect(),
            told: false,
        }
    }

    /// Once, when all interfaces are listened to.
    fn just_ready(&mut self) -> bool {
        let now = !self.told && self.interfaces.values().all(|i| i.listens);
        self.told |= now;
        now
    }

    fn line(&mut self, line: &str) -> Option<Frame> {
        let (name, rest) = line.split_once(' ')?;
        let i = self.interfaces.get_mut(name)?;
        if let Some(address) = rest.strip_prefix("address ") {
            i.mac = mac(address)?;
            return Some(i.frame(&self.node, self.switch));
        } else if let Some(address) = rest.strip_prefix("shares ") {
            i.shares.push(mac(address)?);
        } else if rest.starts_with("listening on ") || rest.ends_with("is not up") {
            // Nothing passes a pulled cable, so there is nothing to miss.
            i.listens = true;
        } else if let Some(hex) = rest.strip_prefix("\t0x") {
            let digits: Vec<char> = hex.split_once(':')?.1.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = digits.chunks(2).map(|two| u8::from_str_radix(&two.iter().collect::<String>(), 16));
            i.bytes.extend(bytes.map_while(|b| b.ok()));
            // There is no line that ends a frame, but the first one says how long it is.
            if i.length > 0 && i.bytes.len() >= i.length.min(KEPT) {
                return Some(i.frame(&self.node, self.switch));
            }
        } else {
            let (at, length) = heading(rest)?;
            (i.at, i.length) = (at, length);
            i.bytes.clear();
        }
        None
    }
}

/// The time in microseconds and the length, from the line above a frame.
fn heading(line: &str) -> Option<(u64, usize)> {
    let (seconds, rest) = line.split_once(' ')?;
    let (seconds, micros) = seconds.split_once('.')?;
    let at = seconds.parse::<u64>().ok()? * 1_000_000 + micros.parse::<u64>().ok()?;
    let length = rest.split_once("length ")?.1;
    let end = length.find(|c: char| !c.is_ascii_digit()).unwrap_or(length.len());
    // Of the older kind of frame it says the length that is written in it, which leaves out the
    // header.
    let header = if rest.contains(", 802.3, length ") { 14 } else { 0 };
    Some((at, length[..end].parse::<usize>().ok()? + header))
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_core::{Plan, Traffic, plan};

    fn demo() -> Plan {
        plan(&include_str!("../../examples/demo.toml").parse().unwrap())
    }

    #[test]
    fn frames_are_put_together_from_mixed_lines() {
        let mut r = Reader::new(demo().node("r1").unwrap());
        let mut feed = |text: &str| text.lines().filter_map(|l| r.line(l)).collect::<Vec<_>>();
        let got = feed(
            "eth0:in address 02:00:00:00:00:01\n\
             eth1:in address 02:00:00:00:00:02\n\
             eth0:in tcpdump: verbose output suppressed, use -v[v]... for full protocol decode\n\
             eth0:in 1798633433.918422 02:00:00:00:00:03 > 02:00:00:00:00:01, ethertype IPv4 (0x0800), length 18: x length 4\n\
             eth0:in \t0x0000:  0001 0203 0405 0607 0809 0a0b 0c0d 0e0f\n\
             eth1:in 1798633433.000007 02:00:00:00:00:03 > 02:00:00:00:00:01, ethertype IPv4 (0x0800), length 3: y\n\
             eth1:in \t0x0000:  ff00 01\n\
             eth0:in \t0x0010:  1011\n",
        );
        let (hello, got): (Vec<_>, Vec<_>) = got.into_iter().partition(|f| f.bytes.is_empty());
        assert_eq!(
            hello.iter().map(|f| f.mac[5]).collect::<Vec<_>>(),
            [1, 2],
            "each interface is introduced"
        );
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].link.as_str(), got[0].at, got[0].bytes.len()),
            ("r1-pc2", 1_798_633_433_000_007, 3)
        );
        assert_eq!((got[1].link.as_str(), got[1].length, got[1].bytes[17]), ("pc1-r1", 18, 0x11));
        assert_eq!(got[1].mac, [2, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn a_node_is_ready_once_all_its_interfaces_are() {
        let mut r = Reader::new(demo().node("r1").unwrap());
        r.line("eth0:in listening on eth0, link-type EN10MB (Ethernet), snapshot length 600 bytes");
        r.line("eth0:out listening on eth0");
        r.line("eth1:out listening on eth1");
        assert!(!r.just_ready());
        r.line("eth1:in listening on eth1, link-type EN10MB (Ethernet), snapshot length 600 bytes");
        assert!(r.just_ready());
        assert!(!r.just_ready());
        let mut unplugged = Reader::new(demo().node("pc1").unwrap());
        unplugged
            .line("eth0:inout tcpdump: verbose output suppressed, use -v[v]... for full protocol decode");
        assert!(!unplugged.just_ready());
        unplugged.line("eth0:inout tcpdump: eth0: That device is not up");
        assert!(unplugged.just_ready());
    }

    #[test]
    fn a_switch_is_asked_which_way_a_frame_went_and_a_leg_is_not_asked_at_all() {
        let p = plan(&include_str!("../../examples/vlans.toml").parse().unwrap());
        assert!(script(p.node("r1").unwrap()).contains("for i in eth0; do for way in in out;"));
        let sw2 = p.node("sw2").unwrap();
        assert!(script(sw2).contains("for i in eth0 eth1 eth2 eth3; do for way in in out;"));
        let mut r = Reader::new(sw2);
        r.line("eth2:in listening on eth2");
        assert_eq!(r.interfaces.values().filter(|i| i.listens).count(), 1);
        for (way, sent) in [("in", false), ("out", true)] {
            // Recorded. 38 is what the frame says itself, and it is 52 bytes long.
            let recorded = "1798639068.541890 02:eb:ac:f5:d0:1d > 01:80:c2:00:00:00, 802.3, length 38: LLC, \
                 dsap STP (0x42) Individual, ssap STP (0x42) Command, ctrl 0x03: STP 802.1d, length 35\n\
                 \t0x0000:  0180 c200 0000 02eb acf5 d01d 0026 4242\n\
                 \t0x0010:  0300 0000 0000 1000 0213 d9aa ab9a 0000\n\
                 \t0x0020:  0000 1000 0213 d9aa ab9a 8002 0000 0600\n\
                 \t0x0030:  0100 0400";
            let frames: Vec<_> =
                recorded.split('\n').filter_map(|l| r.line(&format!("eth2:{way} {l}"))).collect();
            assert_eq!(frames.len(), 1);
            assert_eq!((frames[0].link.as_str(), frames[0].sent), ("sw2-staff2", Some(sent)));
            assert_eq!(frames[0].bytes.len(), 52);
            assert_eq!(networking_lab_core::Packet::read(&frames[0].bytes).title, "STP I am the root");
        }
    }

    /// Recorded in the ring: `ping -c1 srv` and `curl -4 http://srv/` on pc1.
    #[test]
    fn a_recorded_ping_and_page_go_over_every_cable() {
        let ring = plan(&include_str!("../../examples/ring.toml").parse().unwrap());
        let mut traffic = Traffic::default();
        for part in include_str!("../tests/ring.capture").split("== ").skip(1) {
            let (node, lines) = part.split_once('\n').unwrap();
            let mut node = ring.node(node).unwrap().clone();
            // Recorded when routers were asked for both ways at once, as hosts are.
            node.kind = Kind::Host;
            let mut reader = Reader::new(&node);
            lines
                .lines()
                .map(|l| l.split_once(' ').map_or(String::new(), |(i, rest)| format!("{i}:inout {rest}")))
                .filter_map(|l| reader.line(&l))
                .for_each(|f| assert!(traffic.add(f)));
        }
        let all = traffic.journeys(|_| false);
        let seen: Vec<String> =
            all.iter().filter(|j| !j.housekeeping).map(|j| format!("{}: {}", j.way(), j.title)).collect();
        for want in [
            "pc1 → r1 → r3 → srv: ICMPv6 echo request",
            "srv → r3 → r1 → pc1: ICMPv6 echo reply",
            "pc1 → r1 → r3 → srv: TCP SYN",
            "srv → r3 → r1 → pc1: TCP SYN ACK",
            "pc1 → r1 → r3 → srv: HTTP GET /",
            "srv → r3 → r1 → pc1: HTTP 200 OK",
        ] {
            assert!(seen.iter().any(|s| s == want), "{want} is not in {seen:#?}");
        }
        assert!(all.iter().any(|j| j.title == "OSPF hello" && j.housekeeping));
        assert!(!seen.iter().any(|s| s.contains('✗')), "{seen:#?}");
        let page = all.iter().find(|j| j.title == "HTTP GET /").unwrap();
        let changed = page.hops[1].packet.layers.iter().filter(|l| l.fields.iter().any(|f| f.was.is_some()));
        assert_eq!(changed.map(|l| l.osi).collect::<Vec<_>>(), [2, 3], "routers do not read a page");
    }
}

// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the command line prints. Values in, text out.

use networking_lab_core::packet::OSI;
use networking_lab_core::{Family, Journey, Kind, Level, Plan};
use networking_lab_engine::{Drift, Foreign, Path, Reach, Record, Seen};

/// Columns as wide as their widest cell.
pub fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |i: usize| rows.iter().filter_map(|r| r.get(i)).map(|c| c.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(width).collect();
    let mut out = String::new();
    for row in rows {
        let line: String = row.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}  ")).collect();
        out += line.trim_end();
        out.push('\n');
    }
    out
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|c| c.to_string()).collect()
}

/// Several values of one thing below each other, with the name only on the first line.
fn block(rows: &mut Vec<Vec<String>>, first: &[&str], columns: &[Vec<String>]) {
    let lines = columns.iter().map(Vec::len).max().unwrap_or(0).max(1);
    for i in 0..lines {
        let mut cells: Vec<String> =
            first.iter().map(|c| if i == 0 { c.to_string() } else { String::new() }).collect();
        cells.extend(columns.iter().map(|c| c.get(i).cloned().unwrap_or_default()));
        rows.push(cells);
    }
}

pub fn plan(plan: &Plan) -> String {
    let mut links = vec![row(&["LINK", "KIND", "CARRIES"])];
    for n in &plan.networks {
        let kind = format!("{:?}{}", n.kind, if n.external { ", external" } else { "" }).to_lowercase();
        let carries = match &n.port {
            Some(port) => vec![port.to_string()],
            None => n.subnets.iter().map(|s| s.to_string()).collect(),
        };
        block(&mut links, &[&n.name, &kind], &[carries]);
    }
    let mut nodes = vec![row(&["NODE", "KIND", "INTERFACE", "ADDRESS", "ROUTES"])];
    for n in &plan.nodes {
        let mut interfaces = Vec::new();
        let mut addresses = Vec::new();
        for i in &n.interfaces {
            interfaces.push(format!("{} on {}", i.name, i.link));
            addresses.extend(i.addresses.iter().map(|a| a.to_string()));
            interfaces.resize(interfaces.len().max(addresses.len()), String::new());
            addresses.resize(interfaces.len(), String::new());
        }
        let routes = n.routes.iter().map(|r| r.to_string()).collect();
        block(&mut nodes, &[&n.name, n.kind.id()], &[interfaces, addresses, routes]);
    }
    format!("{}\n{}", table(&links), table(&nodes))
}

pub fn diagnostics(plan: &Plan) -> String {
    let mut list: Vec<_> = plan.diagnostics.iter().collect();
    list.sort_by_key(|d| d.level != Level::Error);
    list.iter().map(|d| format!("{d}\n")).collect()
}

pub fn status(seen: &Seen, drift: Option<&[Drift]>, foreign: Option<&[Foreign]>) -> String {
    let mut out = String::new();
    if seen.is_empty() {
        out += "Nothing is running.\n";
    } else {
        let mut rows = vec![row(&["NODE", "KIND", "STATUS", "INTERFACE", "ADDRESS"])];
        for n in &seen.nodes {
            let status =
                if n.is_running() { n.status.clone() } else { format!("{} ({})", n.status, n.exit_code) };
            let (mut names, mut addresses) = (Vec::new(), Vec::new());
            for i in n.interfaces.iter().flatten() {
                names.push(match &i.state {
                    _ if !i.up => format!("{} (unplugged)", i.name),
                    Some(state) if state != "forwarding" => format!("{} ({state})", i.name),
                    _ => i.name.clone(),
                });
                addresses.extend(i.addresses.iter().map(|a| a.to_string()));
                names.resize(names.len().max(addresses.len()), String::new());
                addresses.resize(names.len(), String::new());
            }
            block(&mut rows, &[&n.name, &n.kind, &status], &[names, addresses]);
        }
        out += &table(&rows);
    }
    match drift {
        Some([]) => out += "\nMatches the topology.\n",
        Some(drift) if !seen.is_empty() => {
            out += "\nDiffers from the topology:\n";
            for d in drift {
                out += &format!("  {}: {}\n", d.what, d.message);
            }
        }
        _ => {}
    }
    if let Some(foreign) = foreign {
        let mut rows = vec![row(&["CONTAINERS OF OTHERS", "STATUS", "IMAGE"])];
        rows.extend(foreign.iter().map(|f| vec![f.name.clone(), f.status.clone(), f.image.clone()]));
        out += &format!("\n{}", table(&rows));
    }
    out
}

/// A square of nodes. Each cell has a mark for IPv4 and one for IPv6.
pub fn reach(plan: &Plan, reach: &[Reach]) -> String {
    let mut rows = vec![vec!["FROM \\ TO".to_string()]];
    // A switch has no address to ping.
    let nodes = || plan.nodes.iter().filter(|n| n.kind != Kind::Switch);
    rows[0].extend(nodes().map(|n| n.name.clone()));
    for from in nodes() {
        let mut cells = vec![from.name.clone()];
        for to in nodes() {
            let mark = |family, yes: &str| {
                let r = reach.iter().find(|r| r.from == from.name && r.to == to.name && r.family == family);
                r.map_or("·", |r| if r.ok { yes } else { "x" }).to_string()
            };
            let cell = if from.name == to.name {
                String::new()
            } else {
                mark(Family::V4, "4") + " " + &mark(Family::V6, "6")
            };
            cells.push(cell);
        }
        rows.push(cells);
    }
    format!(
        "{}\n4, 6: answers over IPv4, IPv6   x: no answer   ·: one of the two does not speak it\n",
        table(&rows)
    )
}

/// One line for each node on the way, and why it ends where it does.
pub fn paths(paths: &[Path]) -> String {
    let one = |p: &Path| {
        let mut out = format!("{}: {} to {}\n", p.family, p.from, p.to);
        let mut rows = vec![vec![String::new(), p.from.clone()]];
        for hop in &p.hops {
            let node = match (&hop.node, hop.address) {
                (Some(n), _) => n,
                (None, Some(_)) => "outside",
                (None, None) => "no answer",
            };
            let link = hop.link.as_ref().map_or(String::new(), |l| format!("over {l}"));
            let address = hop.address.map_or(String::new(), |a| a.to_string());
            let ms = hop.ms.map_or(String::new(), |ms| format!("{ms:.2} ms"));
            rows.push(vec![String::new(), node.to_string(), address, link, ms]);
        }
        out += &table(&rows);
        out + &p.reason.as_ref().map_or(String::new(), |r| format!("  x  {r}\n"))
    };
    paths.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// What belongs together, one below the other to compare.
pub fn connections(journeys: &[Journey]) -> String {
    let all = networking_lab_core::connections(journeys.iter().enumerate());
    let rows: Vec<_> = all.iter().map(|c| vec![format!("  {}", c.title()), c.summary()]).collect();
    if rows.is_empty() { String::new() } else { format!("\nConnections:\n{}", table(&rows)) }
}

/// One line for each packet, and with `layers` what it said on each link. Times count from `start`.
pub fn journeys(journeys: &[Journey], start: u64, layers: bool) -> String {
    let ms = |at: u64| format!("{:.3} ms", at.saturating_sub(start) as f64 / 1000.0);
    let line = |j: &Journey| vec![format!("{:>12}", ms(j.hops[0].at)), j.way(), j.title.clone()];
    if !layers {
        return table(&journeys.iter().map(line).collect::<Vec<_>>());
    }
    let mut out = String::new();
    for j in journeys {
        out += &format!("{}\n", line(j).join("  "));
        for (nth, hop) in j.hops.iter().enumerate() {
            out += &format!("  {} on {}, {} bytes\n", j.leg(nth), hop.link, hop.length);
            // Said in full once, and then only what a node changed.
            let mut rows = Vec::new();
            for l in hop.packet.layers.iter().rev() {
                let changes = l.fields.iter().filter_map(|f| Some((f, f.was.as_ref()?)));
                let changes: Vec<_> =
                    changes.map(|(f, was)| format!("{} {}, was {was}", f.name, f.value)).collect();
                if nth > 0 && changes.is_empty() && !l.added {
                    continue;
                }
                let text = if nth == 0 || l.added { l.summary.clone() } else { changes.join("; ") };
                let name = format!("    {} {}", l.osi, OSI[usize::from(l.osi) - 1].0);
                rows.push(vec![name, l.protocol.clone(), text]);
            }
            out += &table(&rows);
        }
        out.push('\n');
    }
    out
}

pub fn log(records: &[Record]) -> String {
    let rows: Vec<_> = records
        .iter()
        .map(|r| {
            let time = r.time.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%F %T").to_string();
            let exit = r.exit.map_or("timed out".to_string(), |e| format!("exit {e}"));
            vec![time, exit, format!("{:.2}s", r.seconds), r.command.clone()]
        })
        .collect();
    table(&rows)
}

// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line shell. It turns words into calls on `App` and `Lab`, and holds no rule of
//! its own: anything decided here would have to be decided again in the next shell.

mod report;

use std::io::{IsTerminal, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand, ValueEnum};
use ipnet::IpNet;
use networking_lab_core::journey::MAX_FRAMES;
use networking_lab_core::{
    App, Command as Verb, Dhcp, Edit, Family, Journey, Kind, LinkChange, NodeChange, Plan, Position, Route,
    Routing, Traffic, third_party,
};
use networking_lab_engine::{
    CommandObserver, Engine, Flavor, Lab, Mend, Record, asking, drift, engine, leftovers, render, to_recreate,
};
use serde_json::json;

type Error = Box<dyn std::error::Error>;
type Result<T = ()> = std::result::Result<T, Error>;

/// Draw networks of hosts and routers and run them on podman or docker.
#[derive(Parser)]
#[command(name = "networking-lab", version)]
struct Cli {
    /// podman, docker, nerdctl or a path [default: the first that answers]
    #[arg(long, global = true, env = "NETWORKING_LAB_ENGINE")]
    engine: Option<String>,
    #[arg(long, global = true, value_enum, default_value = "text")]
    format: Format,
    /// Keep undo history in this file between commands
    #[arg(long, global = true, value_name = "FILE")]
    session: Option<PathBuf>,
    /// Also show the engine commands that only ask
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Host,
    Router,
    Server,
    Switch,
}

impl From<KindArg> for Kind {
    fn from(k: KindArg) -> Kind {
        match k {
            KindArg::Host => Kind::Host,
            KindArg::Router => Kind::Router,
            KindArg::Server => Kind::Server,
            KindArg::Switch => Kind::Switch,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum RoutingArg {
    Static,
    Ospf,
}

#[derive(Clone, Copy, ValueEnum)]
enum DhcpArg {
    Client,
    Server,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum IpArg {
    Ipv4,
    Ipv6,
    Both,
}

#[derive(Subcommand)]
enum Command {
    /// Start an empty topology
    New {
        file: PathBuf,
        /// [default: the name of the file]
        #[arg(long)]
        name: Option<String>,
    },
    /// Take back the last edit made with the same --session
    Undo { file: PathBuf },
    /// Repeat the edit just undone
    Redo { file: PathBuf },
    /// Add a host, a router, a server or a switch
    Add {
        file: PathBuf,
        node: String,
        #[arg(long, value_enum, default_value = "host")]
        kind: KindArg,
    },
    /// Remove a node and its cables
    Remove { file: PathBuf, node: String },
    /// Give a node another name, or the lab with --lab
    Rename {
        file: PathBuf,
        #[arg(required_unless_present = "lab", requires = "to")]
        node: Option<String>,
        to: Option<String>,
        /// Rename the lab. One that runs keeps its old name, so take it down first
        #[arg(long, value_name = "NAME", conflicts_with = "node")]
        lab: Option<String>,
    },
    /// Change a node
    Set(SetArgs),
    /// Place a node on the canvas
    #[command(allow_negative_numbers = true)]
    Move { file: PathBuf, node: String, x: f64, y: f64 },
    /// Join two nodes with a cable, or more with one that all of them hear
    Connect {
        file: PathBuf,
        #[arg(required = true)]
        nodes: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        /// Up to one IPv4 and one IPv6 subnet [default: a free one of each]
        #[arg(long)]
        subnet: Vec<IpNet>,
        /// Connect it to the world outside the lab
        #[arg(long)]
        external: bool,
        /// On a switch, the VLAN of frames without a tag [default: 1, and none beside --vlans]
        #[arg(long)]
        vlan: Option<u16>,
        /// On a switch, the VLANs whose frames carry a tag, like 10,20. This makes a trunk
        #[arg(long, value_delimiter = ',')]
        vlans: Vec<u16>,
    },
    /// Add a node to a link
    Attach {
        file: PathBuf,
        link: String,
        node: String,
        #[arg(long)]
        address: Vec<IpAddr>,
    },
    /// Take a node off a link
    Detach { file: PathBuf, link: String, node: String },
    /// Remove a link
    Disconnect { file: PathBuf, link: String },
    /// Change a link
    SetLink {
        file: PathBuf,
        link: String,
        #[arg(long)]
        subnet: Vec<IpNet>,
        #[arg(long)]
        external: Option<bool>,
        /// NODE=ADDRESS, NODE=ADDRESS,ADDRESS or NODE=auto
        #[arg(long)]
        address: Vec<String>,
        /// On a switch, the VLAN of frames without a tag. Without --vlans it stops being a trunk
        #[arg(long)]
        vlan: Option<u16>,
        /// On a switch, the VLANs whose frames carry a tag, like 10,20
        #[arg(long, value_delimiter = ',')]
        vlans: Vec<u16>,
    },
    /// Show addresses, routes and problems
    Plan { file: PathBuf },
    /// Show the files placed in a node, or print one
    Files { file: PathBuf, node: String, path: Option<String> },
    /// Show the engine commands as a script
    Render { file: PathBuf },
    /// Start the lab, leaving what already runs alone
    Up {
        file: PathBuf,
        /// Print the commands and run nothing
        #[arg(long)]
        dry_run: bool,
        /// Remove these nodes and make them again; all of them if none are named
        #[arg(long, value_name = "NODE", num_args = 0..)]
        recreate: Option<Vec<String>>,
        /// Remove the containers and networks that the topology no longer has
        #[arg(long)]
        prune: bool,
        /// Do not ask before removing
        #[arg(short, long)]
        yes: bool,
    },
    /// Remove the lab's containers and networks
    Down {
        /// A topology file, or the name of a running lab
        lab: String,
        #[arg(short, long)]
        yes: bool,
    },
    /// Show what is running and how it differs from the topology
    Status {
        /// A topology file, or the name of a running lab [default: list the labs]
        lab: Option<String>,
        /// Also show containers that are not the lab's
        #[arg(long)]
        foreign: bool,
    },
    /// Ping between all nodes over IPv4 and IPv6
    Check {
        file: PathBuf,
        /// Keep trying this many seconds, for routing protocols to settle
        #[arg(long, default_value = "15")]
        wait: u64,
    },
    /// Show which way packets go between two nodes, and where they stop
    Path { file: PathBuf, from: String, to: String },
    /// Pull a link's cables out of a running lab, or only one node's
    Unplug { file: PathBuf, link: String, node: Option<String> },
    /// Put unplugged cables back
    Plug { file: PathBuf, link: String, node: Option<String> },
    /// Show packets travel through a running lab: while a command runs in a node, or until Ctrl+C
    Packets {
        file: PathBuf,
        /// Also show what nobody asked for, such as routers greeting each other
        #[arg(long)]
        all: bool,
        /// Show the layers of each packet on each link, and what the routers changed
        #[arg(long)]
        layers: bool,
        /// Where to run COMMAND
        node: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Follow nodes as they start and stop
    Watch { lab: String },
    /// Open a terminal on a node (vtysh on a router), or run a command there
    Exec {
        lab: String,
        node: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Show everything the engine knows about a node
    Inspect { lab: String, node: String },
    /// Show a node's output
    Logs {
        lab: String,
        node: String,
        #[arg(short, long)]
        follow: bool,
    },
    /// List the engine commands that were run
    Log {
        #[arg(short = 'n', long, default_value = "30")]
        lines: usize,
        /// Only those that changed something
        #[arg(long)]
        changes: bool,
    },
    /// Build one of the project's images, or all
    Build { image: Option<String> },
    /// List every verb a shell offers
    Commands,
    /// Show what this program is built from, and the licences of that
    Licences {
        /// One line each, without the texts
        #[arg(long)]
        list: bool,
    },
}

#[derive(Args)]
struct SetArgs {
    file: PathBuf,
    node: String,
    #[arg(long, value_enum)]
    kind: Option<KindArg>,
    /// An image, or "default"
    #[arg(long)]
    image: Option<String>,
    /// The IP versions it speaks
    #[arg(long, value_enum)]
    ip: Option<IpArg>,
    #[arg(long, value_enum)]
    routing: Option<RoutingArg>,
    /// Default gateway, one per IP version. Replaces those there are
    #[arg(long)]
    gateway: Vec<IpAddr>,
    #[arg(long, conflicts_with = "gateway")]
    no_gateway: bool,
    /// Like "10.0.3.0/24 via 10.0.2.2". Replaces those there are
    #[arg(long)]
    route: Vec<Route>,
    #[arg(long, conflicts_with = "route")]
    no_routes: bool,
    /// Place a file in the node
    #[arg(long = "file", value_name = "PATH-IN-NODE=FILE-HERE")]
    file_in: Vec<String>,
    #[arg(long, value_name = "PATH")]
    no_file: Vec<String>,
    /// A switch's place in the spanning tree, a multiple of 4096. The lowest becomes the root
    #[arg(long)]
    priority: Option<u16>,
    #[arg(long, conflicts_with = "priority")]
    no_priority: bool,
    /// Ask a router for the addresses, or be the router that hands them out
    #[arg(long, value_enum)]
    dhcp: Option<DhcpArg>,
    /// A command for its shell once it is up. Replaces those there are
    #[arg(long, value_name = "COMMAND")]
    run: Vec<String>,
    #[arg(long, conflicts_with = "run")]
    no_run: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("networking-lab: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Printing to a pipe that was closed, by `head` say, is not an error.
fn print(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

fn print_json(value: &impl serde::Serialize) {
    print(&(serde_json::to_string_pretty(value).expect("plain data") + "\n"));
}

// --- the document --------------------------------------------------------------------------

fn open(file: &Path) -> Result<App> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let app = App::new();
    app.open(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(app)
}

/// Replaces the file in one step, so that a crash leaves the old one.
fn write(file: &Path, text: &str) -> Result {
    // Through a symbolic link, not over it.
    let file = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let problem = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut new = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        new.permissions(std::fs::Permissions::from_mode(0o666)); // less the umask
    }
    let mut new = new.tempfile_in(dir).map_err(problem)?;
    new.write_all(text.as_bytes()).map_err(problem)?;
    if let Ok(old) = std::fs::metadata(&file) {
        new.as_file().set_permissions(old.permissions()).map_err(problem)?;
    }
    new.persist(&file).map_err(|e| problem(e.error))?;
    Ok(())
}

/// Opens the file, changes it, and stores it with its history.
fn change(cli: &Cli, file: &Path, act: impl FnOnce(&App) -> Result) -> Result {
    let app = open(file)?;
    if let Some(text) = cli.session.as_ref().and_then(|s| std::fs::read_to_string(s).ok()) {
        app.restore_session(serde_json::from_str(&text).map_err(|e| format!("not a session file: {e}"))?);
    }
    act(&app)?;
    if app.is_dirty() {
        write(file, &app.text())?;
        app.mark_saved();
    }
    if let Some(session) = &cli.session {
        write(session, &serde_json::to_string(&app.session())?)?;
    }
    if cli.format == Format::Json {
        print_json(&json!({ "can_undo": app.can_undo(), "can_redo": app.can_redo() }));
    }
    Ok(())
}

fn edit(cli: &Cli, file: &Path, edits: Vec<Edit>) -> Result {
    change(cli, file, |app| Ok(app.apply_all(&edits)?))
}

fn node_changes(a: &SetArgs) -> Result<Vec<NodeChange>> {
    let mut out = Vec::new();
    out.extend(a.kind.map(|k| NodeChange::Kind(k.into())));
    out.extend(a.image.clone().map(|i| NodeChange::Image((i != "default").then_some(i))));
    out.extend(a.ip.map(|ip| {
        NodeChange::Families(match ip {
            IpArg::Ipv4 => vec![Family::V4],
            IpArg::Ipv6 => vec![Family::V6],
            IpArg::Both => Family::ALL.to_vec(),
        })
    }));
    out.extend(a.routing.map(|r| {
        NodeChange::Routing(match r {
            RoutingArg::Static => Routing::Static,
            RoutingArg::Ospf => Routing::Ospf,
        })
    }));
    if a.no_gateway || !a.gateway.is_empty() {
        out.push(NodeChange::Gateways(a.gateway.clone()));
    }
    if a.no_routes || !a.route.is_empty() {
        out.push(NodeChange::Routes(a.route.clone()));
    }
    for pair in &a.file_in {
        let (path, from) = pair.split_once('=').ok_or("--file wants PATH-IN-NODE=FILE-HERE")?;
        let content = std::fs::read_to_string(from).map_err(|e| format!("{from}: {e}"))?;
        out.push(NodeChange::File { path: path.into(), content: Some(content) });
    }
    out.extend(a.no_file.iter().map(|p| NodeChange::File { path: p.clone(), content: None }));
    out.extend(a.dhcp.map(|d| {
        NodeChange::Dhcp(match d {
            DhcpArg::Client => Some(Dhcp::Client),
            DhcpArg::Server => Some(Dhcp::Server),
            DhcpArg::Off => None,
        })
    }));
    if a.no_run || !a.run.is_empty() {
        out.push(NodeChange::Run(a.run.clone()));
    }
    if a.no_priority || a.priority.is_some() {
        out.push(NodeChange::Priority(a.priority));
    }
    if out.is_empty() {
        return Err("nothing to set; see `networking-lab set --help`".into());
    }
    Ok(out)
}

/// A plan without errors, its warnings printed.
fn good_plan(file: &Path) -> Result<Plan> {
    let plan = open(file)?.plan();
    if !plan.is_ok() {
        return Err(
            format!("{} has problems\n{}", file.display(), report::diagnostics(&plan).trim_end()).into()
        );
    }
    eprint!("{}", report::diagnostics(&plan));
    Ok(plan)
}

// --- the engine ----------------------------------------------------------------------------

/// Shows every command that changes something, as it runs.
struct Echo {
    all: bool,
}

impl CommandObserver for Echo {
    fn starts(&self, command: &str, changes: bool) {
        if changes || self.all {
            eprintln!("$ {command}");
        }
    }
    fn ended(&self, _: &Record) {}
}

fn find_engine(cli: &Cli) -> Result<Arc<Engine>> {
    let engine = Engine::find(cli.engine.as_deref())?;
    engine.observe(Arc::new(Echo { all: cli.verbose }));
    Ok(Arc::new(engine))
}

/// The lab a word means, and its plan if the word is a file.
fn find_lab(cli: &Cli, word: &str) -> Result<(Lab, Option<Plan>)> {
    let engine = find_engine(cli)?;
    if Path::new(word).is_file() {
        let plan = open(Path::new(word))?.plan();
        return Ok((Lab::new(engine, &plan.lab), Some(plan)));
    }
    if Lab::list(&engine)?.iter().any(|l| l == word) {
        return Ok((Lab::new(engine, word), None));
    }
    Err(format!("{word} is neither a file nor a lab on {}", engine.name()).into())
}

fn confirm(question: &str, yes: bool) -> Result {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err("not asking without a terminal; pass --yes to go ahead".into());
    }
    eprint!("{question} [y/N] ");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if matches!(answer.trim(), "y" | "Y" | "yes") { Ok(()) } else { Err("nothing was removed".into()) }
}

/// Hands this terminal over to a command.
fn become_command(argv: &[String]) -> Result<ExitCode> {
    let mut command = std::process::Command::new(&argv[0]);
    command.args(&argv[1..]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    Ok(ExitCode::from(command.status()?.code().unwrap_or(1) as u8))
}

/// Hands over journeys once nothing more is to come for them, with the time of the first one.
fn packets(
    lab: &Lab,
    plan: &Plan,
    node: Option<&str>,
    command: &[String],
    all: bool,
    tell: impl Fn(&[Journey], u64),
) -> Result<ExitCode> {
    /// The nodes speak for themselves, and one may be slower to say what it saw.
    const SETTLED: Duration = Duration::from_millis(400);
    let argv = match node {
        Some(node) if command.is_empty() => {
            return Err(format!("say what {node} should run, such as: ping -c1 NODE").into());
        }
        Some(node) => Some(lab.exec_command(node, command, false)?),
        None => None,
    };
    let seen = Arc::new(Mutex::new(Traffic::default()));
    let into = seen.clone();
    let capture = lab.packets(plan, move |f| {
        into.lock().unwrap().add(f);
    })?;
    let outside = |link: &str| plan.networks.iter().any(|n| n.name == link && n.external);
    let now = || {
        let traffic = seen.lock().unwrap().clone();
        let shown = traffic.journeys(outside).into_iter().filter(|j| all || !j.housekeeping);
        (shown.collect::<Vec<_>>(), traffic.is_full())
    };
    if let Some(argv) = argv {
        let mut program = std::process::Command::new(&argv[0]);
        // What it prints is not part of the answer.
        let status = program.args(&argv[1..]).stdin(Stdio::null()).stdout(std::io::stderr()).status()?;
        std::thread::sleep(SETTLED);
        drop(capture);
        let (journeys, _) = now();
        tell(&journeys, journeys.first().map_or(0, |j| j.hops[0].at));
        return Ok(ExitCode::from(status.code().unwrap_or(1) as u8));
    }
    let (mut told, mut start) = (0, 0);
    loop {
        std::thread::sleep(SETTLED);
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?.saturating_sub(SETTLED).as_micros() as u64;
        let (journeys, full) = now();
        let new = |j: &Journey| j.hops[0].at > told && j.hops[0].at <= time;
        let journeys: Vec<_> = journeys.into_iter().filter(new).collect();
        if let (Some(first), Some(last)) = (journeys.first(), journeys.last()) {
            start = if start == 0 { first.hops[0].at } else { start };
            told = last.hops[0].at;
            tell(&journeys, start);
        }
        if full {
            return Err(format!("stopped after {MAX_FRAMES} frames").into());
        }
    }
}

fn run(cli: &Cli) -> Result<ExitCode> {
    let json = cli.format == Format::Json;
    match &cli.command {
        Command::New { file, name } => {
            if file.exists() {
                return Err(format!("{} already exists", file.display()).into());
            }
            let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let app = App::new();
            app.create(name.as_ref().unwrap_or(&stem))?;
            write(file, &app.text())?;
        }
        Command::Undo { file } | Command::Redo { file } => {
            let undo = matches!(cli.command, Command::Undo { .. });
            change(cli, file, |app| match if undo { app.undo() } else { app.redo() } {
                true => Ok(()),
                false if cli.session.is_none() => Err("history is kept only with --session".into()),
                false => Err(format!("nothing to {}", if undo { "undo" } else { "redo" }).into()),
            })?;
        }
        Command::Add { file, node, kind } => {
            edit(cli, file, vec![Edit::AddNode { node: node.clone(), kind: (*kind).into() }])?;
        }
        Command::Remove { file, node } => edit(cli, file, vec![Edit::RemoveNode { node: node.clone() }])?,
        Command::Rename { file, node, to, lab } => {
            let lab = lab.iter().map(|to| Edit::RenameLab { to: to.clone() });
            let node =
                node.iter().zip(to).map(|(n, to)| Edit::RenameNode { node: n.clone(), to: to.clone() });
            edit(cli, file, lab.chain(node).collect())?;
        }
        Command::Set(a) => {
            let changes = node_changes(a)?.into_iter();
            edit(
                cli,
                &a.file,
                changes.map(|change| Edit::SetNode { node: a.node.clone(), change }).collect(),
            )?;
        }
        Command::Move { file, node, x, y } => {
            edit(cli, file, vec![Edit::Move { node: node.clone(), to: Position { x: *x, y: *y } }])?;
        }
        Command::Connect { file, nodes, name, subnet, external, vlan, vlans } => {
            let (nodes, name, subnets) = (nodes.clone(), name.clone(), subnet.clone());
            let (external, vlan, vlans) = (*external, *vlan, vlans.clone());
            edit(cli, file, vec![Edit::Connect { nodes, name, subnets, external, vlan, vlans }])?;
        }
        Command::Attach { file, link, node, address } => {
            let (link, node, addresses) = (link.clone(), node.clone(), address.clone());
            edit(cli, file, vec![Edit::Attach { link, node, addresses }])?;
        }
        Command::Detach { file, link, node } => {
            edit(cli, file, vec![Edit::Detach { link: link.clone(), node: node.clone() }])?;
        }
        Command::Disconnect { file, link } => edit(cli, file, vec![Edit::RemoveLink { link: link.clone() }])?,
        Command::SetLink { file, link, subnet, external, address, vlan, vlans } => {
            let mut changes = Vec::new();
            if vlan.is_some() || !vlans.is_empty() {
                changes.push(LinkChange::Vlans { vlan: *vlan, vlans: vlans.clone() });
            }
            if !subnet.is_empty() {
                changes.push(LinkChange::Subnets(subnet.clone()));
            }
            changes.extend(external.map(LinkChange::External));
            for pair in address {
                let (node, list) = pair.split_once('=').ok_or("--address wants NODE=ADDRESS")?;
                let list = list.split(',').filter(|a| *a != "auto");
                let addresses = list
                    .map(|a| a.parse().map_err(|_| format!("{a} is not an IP address")))
                    .collect::<std::result::Result<_, _>>()?;
                changes.push(LinkChange::Addresses { node: node.into(), addresses });
            }
            if changes.is_empty() {
                return Err("nothing to set; see `networking-lab set-link --help`".into());
            }
            let edits = changes.into_iter().map(|change| Edit::SetLink { link: link.clone(), change });
            edit(cli, file, edits.collect())?;
        }
        Command::Plan { file } => {
            if json {
                let plan = open(file)?.plan();
                print_json(&plan);
                return Ok(if plan.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            print(&report::plan(&good_plan(file)?));
        }
        Command::Files { file, node, path } => {
            let plan = good_plan(file)?;
            let node = plan.node(node).ok_or_else(|| format!("no node called {node}"))?;
            match path {
                Some(p) => print(node.files.get(p).ok_or_else(|| format!("{} gets no file {p}", node.name))?),
                None if json => print_json(&node.files),
                None => node.files.keys().for_each(|p| print(&format!("{p}\n"))),
            }
        }
        Command::Render { file } => {
            let (name, flavor) = match &cli.engine {
                // Naming an engine is enough to see its commands; it need not be installed.
                Some(name) => {
                    let e = Engine::at(Path::new(name), None)?;
                    (e.name(), e.flavor())
                }
                None => {
                    Engine::find(None).map_or(("podman".into(), Flavor::Podman), |e| (e.name(), e.flavor()))
                }
            };
            print(&script(&good_plan(file)?, &name, flavor)?);
        }
        Command::Up { file, dry_run, recreate, prune, yes } => {
            let plan = good_plan(file)?;
            let engine = find_engine(cli)?;
            if *dry_run {
                print(&script(&plan, &engine.name(), engine.flavor())?);
                return Ok(ExitCode::SUCCESS);
            }
            let lab = Lab::new(engine, &plan.lab);
            if let Some(nodes) = recreate {
                let what = if nodes.is_empty() { "every node".to_string() } else { nodes.join(", ") };
                confirm(&format!("Remove {what} in lab {} and make it again?", lab.name()), *yes)?;
            }
            match recreate.as_deref() {
                // It starts from nothing, so nothing is left over.
                Some([]) => lab.recreate(&plan, &[])?,
                again if *prune => {
                    let again = again.unwrap_or_default();
                    let old = leftovers(&plan, &lab.observe()?, again);
                    if !old.is_empty() {
                        confirm(&format!("Remove {}, no longer in the topology?", old.join(", ")), *yes)?;
                    }
                    lab.prune(&plan, again)?;
                }
                Some(nodes) => lab.recreate(&plan, nodes)?,
                None => lab.up(&plan)?,
            }
            let mut seen = lab.observe()?;
            // Whoever asks for its addresses has them in a few seconds, or never.
            let until = Instant::now() + Duration::from_secs(12);
            while asking(&plan, &seen) && Instant::now() < until {
                thread::sleep(Duration::from_millis(500));
                seen = lab.observe()?;
            }
            let drift = drift(&plan, &seen);
            if json {
                print_json(&json!({ "lab": lab.name(), "engine": lab.engine().name(), "drift": drift }));
            } else if drift.is_empty() {
                eprintln!("\nLab {} is up on {}.", lab.name(), lab.engine().name());
            } else {
                eprintln!(
                    "\nLab {} is up on {}, but not all is as the topology says:",
                    lab.name(),
                    lab.engine().name()
                );
                drift.iter().for_each(|d| eprintln!("  {}: {}", d.what, d.message));
                let again: Vec<_> = to_recreate(&plan, &seen).into_iter().collect();
                let mut options = String::new();
                if !again.is_empty() {
                    options += &format!(" --recreate {}", again.join(" "));
                }
                if drift.iter().any(|d| d.mend == Mend::Prune) {
                    options += " --prune";
                }
                if !options.is_empty() {
                    eprintln!("To change that: networking-lab up {}{options}", file.display());
                }
            }
        }
        Command::Down { lab, yes } => {
            let (lab, _) = find_lab(cli, lab)?;
            let seen = lab.observe()?;
            if seen.is_empty() {
                eprintln!("Lab {} is not on {}.", lab.name(), lab.engine().name());
                return Ok(ExitCode::SUCCESS);
            }
            eprintln!("Lab {} on {}:", lab.name(), lab.engine().name());
            seen.nodes.iter().for_each(|n| eprintln!("  container {} ({})", n.container, n.status));
            seen.networks.iter().for_each(|n| eprintln!("  network {}", n.name));
            confirm("Remove all of these?", *yes)?;
            lab.down()?;
        }
        Command::Status { lab: None, .. } => {
            let labs = Lab::list(&find_engine(cli)?)?;
            match json {
                true => print_json(&labs),
                false if labs.is_empty() => print("No lab is running.\n"),
                false => labs.iter().for_each(|l| print(&format!("{l}\n"))),
            }
        }
        Command::Status { lab: Some(lab), foreign } => {
            let (lab, plan) = find_lab(cli, lab)?;
            let seen = lab.observe()?;
            let drift = plan.filter(Plan::is_ok).map(|p| drift(&p, &seen));
            let foreign = foreign.then(|| lab.foreign()).transpose()?;
            if json {
                let engine = lab.engine().name();
                print_json(&json!({
                    "lab": lab.name(), "engine": engine, "nodes": seen.nodes, "networks": seen.networks,
                    "drift": drift, "foreign": foreign,
                }));
            } else {
                print(&report::status(&seen, drift.as_deref(), foreign.as_deref()));
            }
        }
        Command::Check { file, wait } => {
            let plan = good_plan(file)?;
            let reach = Lab::new(find_engine(cli)?, &plan.lab).check(&plan, Duration::from_secs(*wait))?;
            if json {
                print_json(&reach);
            } else {
                print(&report::reach(&plan, &reach));
            }
            if reach.iter().any(|r| !r.ok) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Path { file, from, to } => {
            let plan = good_plan(file)?;
            let paths = Lab::new(find_engine(cli)?, &plan.lab).path(&plan, from, to)?;
            if json {
                print_json(&paths);
            } else {
                print(&report::paths(&paths));
            }
            if paths.iter().any(|p| !p.reached) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Unplug { file, link, node } => {
            let plan = good_plan(file)?;
            Lab::new(find_engine(cli)?, &plan.lab).unplug(&plan, link, node.as_deref())?;
        }
        Command::Plug { file, link, node } => {
            let plan = good_plan(file)?;
            Lab::new(find_engine(cli)?, &plan.lab).plug(&plan, link, node.as_deref())?;
        }
        Command::Packets { file, all, layers, node, command } => {
            let plan = good_plan(file)?;
            let lab = Lab::new(find_engine(cli)?, &plan.lab);
            return packets(&lab, &plan, node.as_deref(), command, *all, |journeys, start| match json {
                true => journeys.iter().for_each(|j| {
                    print(&(serde_json::to_string(j).expect("plain data") + "\n"));
                }),
                false => {
                    print(&report::journeys(journeys, start, *layers));
                    // Only a command has an end, and with it whole connections.
                    if node.is_some() {
                        print(&report::connections(journeys));
                    }
                }
            });
        }
        Command::Watch { lab } => {
            let (lab, _) = find_lab(cli, lab)?;
            let watch = lab.watch(move |e| match json {
                true => print(&(serde_json::to_string(&e).expect("plain data") + "\n")),
                false => print(&format!("{}: {}\n", e.node, e.action)),
            })?;
            watch.wait();
        }
        Command::Exec { lab, node, command } => {
            let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            return become_command(&find_lab(cli, lab)?.0.exec_command(node, command, terminal)?);
        }
        Command::Logs { lab, node, follow } => {
            return become_command(&find_lab(cli, lab)?.0.logs_command(node, *follow)?);
        }
        Command::Inspect { lab, node } => print_json(&find_lab(cli, lab)?.0.inspect_node(node)?),
        Command::Log { lines, changes } => {
            let path = engine::log_path().ok_or("no home directory to keep a log in")?;
            let mut records = engine::read_log(&path);
            records.retain(|r| r.changes || !changes);
            let last = &records[records.len().saturating_sub(*lines)..];
            if json { print_json(&last) } else { print(&report::log(last)) }
        }
        Command::Build { image } => {
            let lab = Lab::new(find_engine(cli)?, "");
            match image {
                Some(i) => lab.build(i)?,
                None => {
                    Kind::ALL.iter().try_for_each(|k| lab.build(networking_lab_core::default_image(*k)))?
                }
            }
        }
        Command::Licences { .. } if json => print_json(&third_party::components()),
        Command::Licences { list: false } => print(&third_party::notices()),
        Command::Licences { list: true } => {
            let all = third_party::components().iter();
            print(&report::table(&all.map(|c| vec![c.title(), c.licence.into()]).collect::<Vec<_>>()));
        }
        Command::Commands => {
            if json {
                let all = Verb::ALL.iter();
                let all = all.map(
                    |c| json!({"id": c.id(), "menu": c.menu(), "label": c.label(), "summary": c.summary()}),
                );
                print_json(&all.collect::<Vec<_>>());
            } else {
                let rows: Vec<_> =
                    Verb::ALL.iter().map(|c| vec![c.id().to_string(), c.summary().to_string()]).collect();
                print(&report::table(&rows));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn script(plan: &Plan, engine: &str, flavor: Flavor) -> Result<String> {
    let artifact = render(plan, flavor);
    if !artifact.is_ok() {
        let list: Vec<_> = artifact.diagnostics.iter().map(|d| d.to_string()).collect();
        return Err(format!("this topology cannot run on {engine}\n{}", list.join("\n")).into());
    }
    Ok(artifact.script(engine))
}

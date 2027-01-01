<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Design

Why Networking Lab is shaped the way it is, and what may come next. Sections 1 to 8 are the proposal it
was built from, after the shared-core template ([editor](https://github.com/fwilhe2/editor),
`doc/architecture.md`). Section 9 records how its questions were answered.

**Built:** the core, podman and docker, static and OSPF routing, switches with VLANs and a spanning tree,
DHCP, the base and router images, drift,
events, the command line (phases 0 to 2 below, without the client, server and LDAP images), and a GNOME
shell (`doc/shells/gtk.md`). **Not built:** a terminal shell, and phase 4.

Where the code departs from the proposal:

- The program, its labels and its images are called `networking-lab`, not `netlab`, because
  [netlab](https://netlab.tools) is an existing tool for the same job.
- `lab/` became the crate `engine/`.
- IPv6 is equal to IPv4 throughout, which the proposal did not consider.
- /30 and /31 links work. Docker's isolated gateway mode leaves the gateway's address free. On podman,
  a link too tight for a gateway gets a network without addressing, and the lab sets addresses with
  `ip addr` (`engine/src/render.rs`).

## 1. Goals, in priority order

1. **Easy to use.** One action from a drawn topology to a running lab. Sensible defaults. A probe
   that says what is wrong and how to fix it.
2. **Insight into the running containers.** It should be possible to look deep into each container
   (its raw config, network endpoints, mounts, env, logs, a shell), in the engine's own words.
3. **No assumption about the engine.** podman (rootless included), docker and nerdctl, with room
   for plain Linux namespaces and Kubernetes later.
4. **No assumption of ownership.** The app works alongside the engine and the user's own tools. It
   does not hide state from them, revert their changes, or delete what it did not create.

Goals 2 and 4 limit goal 3: a backend that is engine-agnostic by hiding the engine is not
acceptable.

## 2. The core describes a network

**The core describes a network, never a deployment.** Engine rules
become diagnostics reported by a backend ("on docker, .254 is taken by the gateway"), not rules in
the model.

## 3. Principles

### 3.1 The app is a transparent front-end to the engine, not a manager on top of it

- **The artifact is readable and runnable by hand.** A backend renders the topology into something
  in the engine's own language: a list of CLI commands, or manifests. The user can see it before
  it runs, copy it, and run it without the app.
- **A command log.** Every engine call the app makes is listed verbatim, with its exit status and
  output, and can be copied. You learn the engine by watching it, and a failure shows the exact
  command that failed.
- **Raw inspect.** Container detail is the engine's `inspect` JSON (searchable, not re-modelled into
  app fields), next to what the app generated.
- **State words come from the engine.** `exited (137)` is shown as `exited (137)`, not as a coloured
  dot of the app's own.

### 3.2 No ownership assumed

- **Identity by labels on the engine's objects** (e.g. `io.github.fwilhe2.networking-lab.lab=demo`), not a
  private state file. Anything the engine lists with that label belongs to the lab, however it was
  created.
- **Reality wins over the plan.** A hand-edited container is shown as differing from the topology;
  the user decides what happens (**OQ-1**).
- **Destructive actions touch only labelled objects, and always ask first.** No `down -v`-style
  removal of volumes the app did not create.
- **Unknown containers are shown**, marked foreign and read-only.
- **The lab survives the app.** Closing the window stops nothing.

### 3.3 Template rules that carry over unchanged

From `doc/architecture.md` of the editor template: the core holds every rule and all state and has no UI; the
core pushes changes and shells never poll; whatever a window can do, the CLI can do; verbs are data;
shells follow their own platform's conventions. Order of work: core, CLI, sample script, terminal
shell, one desktop shell, then the rest.

## 4. Architecture

```
core/      topology model, addressing, validation, plan     pure: no I/O, no engine
  ▲
lab/       backends: render plan → artifact, apply, observe  I/O, subprocesses, no UI
  ▲
cli/       networking-lab plan | up | down | status | inspect | exec
ui_gtk/    canvas, command log, container detail, terminal
ui_web/    designer only at first (no engine in a browser); see §7
…
```

### 4.1 Core model

- **Nodes:** host, router, later others. A node *kind* says what it needs ("runs FRR", "plain
  host"), not which image provides it.
- **Links come in two kinds, kept separate from day one:**
  - a **segment** with N members (L2, a switch);
  - a **cable** between exactly two interfaces (point-to-point).

  Engine backends map both to engine networks. Kubernetes and a plain-namespace backend map a cable
  to a veth pair or tunnel and a segment to a bridge or Multus network. A model with only "networks"
  would force a remodel when those backends arrive.
- **Addressing with no engine rules:** /31 and /32 allowed, nothing reserved.
- **Output:** a *plan*: nodes, interfaces, addresses, routes, per-node files (e.g. `frr.conf`). Pure,
  golden-file testable.

### 4.2 Backend contract

Two families must fit one trait:

- **Imperative:** podman, docker and nerdctl, through the shared docker CLI dialect.
- **Declarative:** Kubernetes manifests applied with `kubectl apply`.

Sketch:

```
trait Backend {
    fn probe() -> Availability;            // with a human-readable fix hint
    fn render(&Plan) -> Artifact;          // command list or manifest set; shown before apply
    fn apply(&Artifact, &mut CommandLog);  // runs it, recording every call
    fn observe() -> Stream<Observed>;      // push: `events`, `kubectl get -w`, pidfds
    fn inspect(&NodeRef) -> RawJson;       // passed through unchanged
    fn exec(&NodeRef, argv) -> Command;    // terminals, logs, the CLI
    fn diagnostics(&Plan) -> Vec<Diagnostic>; // engine-specific constraints
    fn remove(&Selector);                  // labelled objects only, after confirmation
}
```

Observed state is always derived from the engine (`ps --filter label=…` plus `inspect`), never from
what the app believes it did. That is what lets it adopt a running lab and see hand-made changes.

## 5. Choices and tradeoffs

### 5.1 Agnostic layer: shared CLI dialect, not compose

podman, docker and nerdctl all speak the docker CLI dialect: `network create --subnet`, `create`,
`cp`, `start`, `exec`, `inspect`, `ps --filter label=`, `events`.

| | Shared CLI dialect (chosen) | Compose |
|---|---|---|
| Portability | all three engines, small quirk table per engine | a separate provider per engine; nerdctl's support is partial *(verify)* |
| Transparency | each step is one visible command | one opaque `up` |
| Version floor | none beyond the engine | compose ≥ 2.23.1 for inline configs today |
| Grouping | labels | project name |

Compose stays available as an **export**, not as the mechanism.

FRR config goes in with `create` → `cp` → `start`, not a bind mount. That keeps it working inside
a macOS VM, the same reason the current app inlines configs.

### 5.2 Who owns the wiring

| | Engine networks (chosen for MVP) | App-owned wiring (veth/bridge via netlink) |
|---|---|---|
| Transparency | visible in `network ls` / `network inspect` | engine reports `network: none`; topology lives only in the app |
| Runs without the app | yes | no |
| Engine quirks | docker gateway takes an address, NAT, no /31, netavark vs CNI differences | identical everywhere |
| Lab features | limited | /31, unnumbered, link up/down, `tc netem` delay and loss, capture on any link |
| Rootless | handled by the engine | must run inside the engine's user namespace (`podman unshare`, rootlesskit's child) |
| Rootful docker, macOS VMs | handled by the engine | needs a helper container with `--privileged --pid=host` *(verify on each engine)* |

App-owned wiring comes back later as an **opt-in**, shown as the `ip`/`tc` commands it runs. It is
also what the Kubernetes and plain-namespace backends need anyway (§6, §7).

### 5.3 Plain Linux namespaces as a backend

Nodes as processes in their own user, network, UTS and mount namespaces, sharing the host
filesystem (as Mininet and CORE do).

For: no daemon, no images, rootless, starts in milliseconds, so it could be a default-run test
rather than a 70-second opt-in suite. The most transparent of all: just processes and `ip netns`.

Against, and why it is not in the MVP:

- Routers need FRR installed on the host, running as root inside the namespace rather than as the
  `frr` user *(verify)*.
- Unprivileged user namespaces are restricted on Ubuntu 24.04 (AppArmor), blocked in Flatpak
  (seccomp), and absent on macOS.
- `unshare(CLONE_NEWUSER)` and `setns` into a user namespace fail in a multi-threaded process, and
  a GTK app is multi-threaded. All namespace work must happen in a separate helper binary (an
  anchor, like podman's pause process), which also holds the namespaces so a lab outlives the
  window.
- Using images instead of host binaries means an OCI unpacker (skopeo + umoci) or crun: a lot more
  work (**OQ-3**).

### 5.4 Ease of use against transparency

These need not conflict, if every layer is one step away:

- Run is one click; by default it shows the command list first, with an option to skip that.
- The command log and raw inspect are always reachable from the container detail, never the only
  view.
- Defaults (images, addressing, routing config) are generated, and every generated file can be
  opened and edited (**OQ-4**).

### 5.5 Images: Debian stable, never Alpine

**Rule: no Alpine images, anywhere.** Every default image is built on Debian stable (today 13,
trixie). That includes helpers such as a wiring helper container (§5.2) or a Kubernetes init
container (§6).

Why Debian rather than Alpine for a lab:

- glibc and the same package names, paths and defaults as a real Debian or Ubuntu host. What you
  learn in the lab transfers.
- The full versions of the tools (iproute2, iputils, tcpdump, `ss`), not BusyBox builds with
  different flags and output.
- FRR, OpenLDAP and the rest come from Debian's own packages, so they are configured the documented
  Debian way.

The price is size: a few hundred MB instead of tens. Layering reduces it, because every image
shares one base that is pulled once.

#### The image family

```
debian:trixie-slim
  └── networking-lab-base     every networking tool; used as-is for plain hosts
        ├── networking-lab-client   desktop-style host: DHCP client, ssh, ldap-utils
        ├── networking-lab-server   Caddy, a web server
        ├── networking-lab-ldap     OpenLDAP (slapd) with a seeded example directory
        └── networking-lab-router   FRR, with vtysh as its command line
```

**networking-lab-base** has the tools you'd want on any node:

- addressing and links: `iproute2`, `bridge`, `ethtool`, `net-tools` (for `ifconfig` habits),
  `arping`, `ndisc6`
- reachability: `iputils-ping`, `traceroute`, `mtr-tiny`, `tcptraceroute`, `hping3`
- capture and inspection: `tcpdump`, `tshark`, `nmap`, `conntrack`, `lldpd`
- sockets and traffic: `netcat-openbsd`, `socat`, `iperf3`, `curl`, `wget`
- name resolution: `bind9-dnsutils` (`dig`, `nslookup`)
- filtering and tunnels: `nftables`, `iptables`, `wireguard-tools`
- basics: `procps`, `less`, `vim-tiny` or `nano`, `openssh-client`, `ca-certificates`

The exact list is **OQ-10**.

**networking-lab-router** installs FRR (OSPF, BGP, IS-IS and the rest; the daemons are enabled through
`/etc/frr/daemons`). `vtysh` is FRR's command line (`configure terminal`,
`show ip route`, `show ip ospf neighbor`). **Opening a terminal on a router starts `vtysh` by
default**, with a plain shell one click away. The terminal command is set per node kind, so this is
data, not a special case. Starting FRR in a container without systemd (`frrinit.sh` or `watchfrr`
in the foreground) needs to be worked out *(verify)*. Debian's FRR or FRR's own Debian repository
(newer releases) is **OQ-11**.

**networking-lab-server** runs Caddy, from Debian. Its page says who answered and who asked, which
shows NAT and the IP version at a glance. The `Caddyfile` is generated, so it can be seen and replaced
like a router's `frr.conf`. DNS and DHCP servers would be images of their own (**OQ-12**).

**networking-lab-ldap** runs `slapd` with a seeded example directory (a few users and groups), set up
through debconf preseeding, so `ldapsearch` from a client works straight away. `networking-lab-client`
carries `ldap-utils`, and could optionally join it via `sssd` (later).

#### Swapping images out

- **Images are data.** Each node kind has a default image in a table (core, like `Command::ALL`),
  and any node can name another. A whole lab can override the defaults. Nothing in the code names a
  specific image.
- **An image contract, not an image.** What a node kind needs is written down and checked: every
  node needs a shell and `ip`; a router needs `vtysh` and FRR's daemons; an LDAP node needs
  `slapd`. The backend can check this before start (`command -v vtysh` in a throwaway container) and
  report a missing piece as a diagnostic. That is what makes "bring your own image" safe.
- **The build files are part of the project and visible**, like the rest of the artifact (§3.1). The
  user can open the Containerfile behind any default image and rebuild it.

#### Pinning Debian

`debian:stable-slim` jumps to the next release on Debian's schedule without warning; a codename
(`debian:trixie-slim`) changes only when bumped on purpose. Pinning the codename and bumping it
deliberately is the proposal; pinning by digest as well, for reproducible builds, is **OQ-13**.

#### Build or pull

- **Pull** from a registry (e.g. `ghcr.io`), multi-arch (amd64 and arm64), built and published by
  CI. Fast first run; Kubernetes needs this, because a cluster cannot see a locally built image.
- **Build locally** with the engine (`podman build`) from the project's Containerfiles. No registry
  needed, and fully transparent, but the first run takes minutes.

Default to pull, with build as a CLI command and menu item. They are published to `ghcr.io/fwilhe2`.
Pulled and built images carry the same labels as containers, so they are identifiable and never
removed without asking (§3.2).

## 6. Kubernetes (after the MVP)

Prior art: **KNE** (Google's Kubernetes Network Emulation) and **clabernetes** (containerlab on
Kubernetes).

### 6.1 The core problem: Kubernetes networking won't build a topology

A pod gets one interface on one flat, routed cluster network. There is nothing like "create a
segment and attach these three pods". Options:

| Approach | How | Cost |
|---|---|---|
| Tunnels inside pods | init container creates VXLAN/GRE/Geneve interfaces to each peer's pod IP | works on any cluster; needs `NET_ADMIN`; MTU loss; peers must find each other's IPs (headless Service or downward API) |
| Multus + secondary CNI (bridge, macvlan, OVS) | a `NetworkAttachmentDefinition` per segment | real L2 Kubernetes can see; needs a cluster admin; bridge and macvlan only reach pods on the same node |
| meshnet-cni (used by KNE) | veth on one node, VXLAN across nodes, from a `Topology` CRD | closest to "just works"; cluster infrastructure someone must install |

Under §3.2, the backend **uses Multus or meshnet if the cluster has them and falls back to in-pod
tunnels**. It never installs cluster infrastructure itself (**OQ-5**).

Router pods need `NET_ADMIN`, `NET_RAW` and `net.ipv4.ip_forward`, which is not on the kubelet's
safe-sysctl list *(verify)*. In practice: privileged pods, or a namespace whose Pod Security level
is `privileged`. Many shared clusters refuse that; the probe must say so plainly.

### 6.2 How the principles map

| Principle | podman / docker / nerdctl | Kubernetes |
|---|---|---|
| Readable artifact | engine commands | Pods, a ConfigMap per `frr.conf`, link definitions |
| Command log | `podman …` | `kubectl …` |
| Raw inspect | `inspect` JSON | `kubectl get pod -o yaml` |
| Identity | container labels | pod labels |
| Drift | compare `inspect` with the plan | server-side apply with field manager `networking-lab`: Kubernetes reports when another manager changed a field |
| Observe | `events` | `kubectl get -l … -w` |

### 6.3 A management deployment

1. **First: no in-cluster component.** The app or CLI uses the user's kubeconfig, applies
   manifests and watches pods. The same shape as the engine backends; installs nothing.
2. **Later, if needed:** a deployment in the cluster, for labs that run without a client attached
   or several users sharing a cluster. The pure core compiles into it unchanged, and it could serve
   the template's `ui_web` shell as a browser UI to the cluster. Costs: RBAC to create pods in a
   namespace, an image to publish, upgrades. The idiomatic form is a `Lab` CRD with a controller,
   but a reconciling controller is exactly "taking ownership": keep it opt-in, and have it create
   the same labelled, readable objects the client would (**OQ-6**).

## 7. Platforms

| Platform | Backends |
|---|---|
| Linux, native package | podman, docker, nerdctl; plain namespaces later |
| Linux, Flatpak | engine access only through `flatpak-spawn --host` or a socket permission *(verify)*; no namespaces |
| macOS | podman machine, Docker Desktop (engines in a VM); no namespaces |
| Windows | engines through WSL or Docker Desktop *(verify)* |
| Browser (`ui_web`) | designer and export only; or a Kubernetes management deployment (§6.3) |

macOS scope is **OQ-2**.

## 8. Plan

### Phase 0: core, no engine

- Topology model with segments and cables, addressing, validation. No engine rules.
- Plan output, golden-file tests.
- The template's deadlock and parity tests.

Done when: the core produces a plan for `pc1 — r1 — pc2` and the tests pass with no I/O.

### Phase 1: CLI and the first backend

- Engine probe for podman, docker and nerdctl, with fix hints (rootless podman socket, `podman
  machine start`, compose not needed).
- Render the plan into the shared CLI dialect, with a per-engine quirk table and engine-specific
  diagnostics.
- Apply one command at a time into a command log. State from `ps --filter label` and `inspect`.
- CLI: `networking-lab plan --engine <e>` prints the commands; `up`, `down`, `status`, `inspect <node>`
  (raw JSON), `exec <node>`, `log` (the command log).
- `examples/sample.sh` driving every CLI command, as the template requires.

- `networking-lab-base` image (§5.5): built locally from the project's Containerfile, used for all three
  nodes. A router with static routes needs only IP forwarding, not FRR.

Done when: three nodes with static routes, "pc1 pings pc2", passes under **rootless podman and
docker**. Two engines from the start keep the dialect honest. nerdctl follows if available in CI
*(verify)*.

### Phase 2: routing and drift

- `networking-lab-router` (FRR, `vtysh` as the default terminal), `networking-lab-client`, `networking-lab-server`,
  `networking-lab-ldap`, with the image contract check.
- Multi-arch images published by CI; pull by default, build on request.
- FRR routers (OSPF), config through `create` → `cp` → `start`.
- Drift: compare observed `inspect` with the plan and report differences (behaviour per **OQ-1**).
- Push observation through `events` instead of polling.
- Foreign containers shown read-only.

### Phase 3: terminal shell, then GNOME shell

- Canvas, command log, container detail built around raw `inspect`, logs and terminal.
- Plan-before-apply dialog.

### Phase 4 and later, each optional

- More kinds of device than host, router and server (Caddy): a proxy or load balancer (HAProxy), then
  LDAP (§5.5). A kind brings its image, a default configuration that can be edited like a
  router's, and a drawing of its own. Images stay Debian stable, which is why it is HAProxy and not Envoy:
  Envoy is not in Debian.
- A check that a server's service answers, not only the server.
- **First:** larger, realistic networks in `examples/`: a small company (office, server network, DMZ, way out), two
  sites joined over a provider, a data centre with leaves and spines, a home with a provider's router.
  Each says in a comment what it shows and what to break. Some wait for the kinds above.
- App-owned wiring as an opt-in (§5.2): /31, link up/down, `tc netem`, capture.
- Plain-namespace backend (§5.3).
- Kubernetes backend, client-side (§6).
- Compose export.
- Other shells per the template.
- Management deployment (§6.3).

## 9. Questions, answered

- **OQ-1, drift:** reported, never repaired unasked. `up --recreate` makes nodes again from the
  topology.
- **OQ-2, macOS:** the unit tests run there in CI. Labs on podman machine are untested.
- **OQ-3, OQ-5, OQ-6:** open, and only matter for backends that do not exist.
- **OQ-4, editing generated files:** they can be viewed, and a file in the topology replaces one.
- **OQ-7, plan before apply:** `up` does not ask. It prints each command as it runs, and `--dry-run`
  prints them all without running any.
- **OQ-8, images:** Debian stable, never Alpine.
- **OQ-9, repository:** this one.
- **OQ-10, tools in the base image:** the full list.
- **OQ-11, FRR:** Debian's package.
- **OQ-12, services:** one image for each, as each has a configuration of its own.
- **OQ-13:** open. Debian is pinned to the codename `trixie`.
- **OQ-14, where images are published:** `ghcr.io/fwilhe2`, by CI, once real labs have run on each
  architecture. `up` pulls what is missing and never replaces an image that is there. `build` makes the same
  images from the Containerfiles inside the program.

### Decided, still to do

Decided by the maintainer on 2027-01-01. Until a line is done, the repository is as it was before; whoever
does it removes the line here.

- **Licences:** split as in `fwilhe2/grind`. Code stays GPL-3.0-or-later, prose becomes CC-BY-4.0, and
  `examples/` becomes MIT, so that a lab somebody starts from an example owes only a credit.
- **Attestation:** yes, so that anyone can check where something was built. Images when they are published,
  packages when they are released.
- **macOS in CI:** weekly and by hand, not on every push, because GitHub often has no runner.
- **Rust version:** fixed in `rust-toolchain.toml` and moved by Dependabot, so that a new lint cannot fail a
  change that did not cause it.
- **Exam practice:** what Debian can do, which is port security, DHCP snooping and a DHCP relay. Rapid
  spanning tree (`mstpd` is not in Debian) and LACP (needs cables without the engine's bridge) stay missing.
- **Names of others:** "Cisco" and "CCNA" go. The guide is renamed and speaks of networking exams in general,
  and the README, `CLAUDE.md` and the note about trademarks follow.
- **`PUSH_TOKEN` for Dependabot:** the maintainer creates it ([third-party.md](third-party.md)).

**What comes first** of phase 4 is the larger networks: they need nothing new and teach the most. There is
**no release yet**; packages stay CI artifacts.

## 10. Known gaps

- nerdctl is accepted but has never been tried.
- The kernel does not configure hosts from router advertisements (SLAAC). Podman turns it off inside
  containers. A host with `dhcp = "client"` can, because dhcpcd does it.
- A switch speaks the older spanning tree protocol, one for all VLANs. It has a bridge of the engine in every
  cable, which keeps LACP and the usual LLDP frames to itself.
- A router hands out addresses only on its own links. There is no relay.
- On Ubuntu with podman, a tcpdump on a quiet cable outlives the look at the packets until the next one comes
  by, because the host's AppArmor profile for tcpdump refuses signals from the container. It does nothing
  meanwhile.
- Images from before DHCP lack dnsmasq and dhcpcd. The command that needs them says so, and
  `networking-lab build` or `podman pull` helps.
- There is no NAT64, so IPv6-only nodes cannot reach IPv4-only ones.
- On docker, a /127 link is refused, because docker does not assign an all-zeros IPv6 address.
- An image of your own is not checked for the tools a node needs. The first command that fails says so.
- Podman refuses a subnet that docker already uses on the same machine, so one lab cannot run on both
  at once.
- Drift covers what the engine and `ip addr` report. A change made inside a node, in `vtysh` say, is not
  noticed.
- A stopped node loses its addresses and routes set from inside; `up` restores them.
- There are no releases. `scripts/install.sh` installs the packages CI built last, or build from source.

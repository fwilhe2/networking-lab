<p align="center">
  <img src="ui_gtk/data/io.github.fwilhe2.NetworkingLab.svg" width="128" alt="">
</p>

<h1 align="center">Networking Lab</h1>

<p align="center">
  Draw a network of hosts, switches, routers and servers, run it in containers, and watch packets travel through it.<br>
  IPv4 and IPv6 are equal citizens.
</p>

![A page is fetched from a server: each packet crosses the drawing, with its OSI layers beside it](doc/images/packets.gif)

Every packet above was captured in a running lab, and is only shown slower. The lab is real: containers
with Debian's own tools, routers that speak OSPF, a web server at the end.

- **Draw it.** Pull cables between nodes. Subnets, addresses and routes are filled in, for both IP versions.
- **Run it** on podman or docker, with one button or one command. Rootless podman is enough.
- **Look inside.** A terminal on every node: `ping`, `tcpdump`, `curl`, `nft`, and `vtysh` on routers.
- **See the packets,** whatever sent them, layer by layer, and what each router changes on the way.
- **Build what offices have:** switches with VLANs, trunks and a spanning tree, DHCP, a firewall with NAT,
  two gateways that share an address.
- **Compare HTTP/1.1, 2 and 3:** the same page three times, over TCP and over UDP, and what each needs for it.
- **Break it.** Pull a cable of the running lab, and watch the routers find another way, or see where a packet
  is lost and why.

| Each layer, and what a router changed | A ping from a terminal, into a pulled cable |
|---|---|
| ![The packet's seven layers. The TTL is 63 and was 64](doc/images/layers.png) | ![The ping stops on the last cable: nobody got it](doc/images/lost.png) |

![A host asks who has an address. The switch passes the question on to three cables at once, with a VLAN tag](doc/images/switches.png)

There is a window for GNOME and a command line, and both do the same things to the same labs. A network is
a text file:

```toml
name = "demo"

[nodes]
pc1 = { kind = "host" }
r1  = { kind = "router" }
pc2 = { kind = "host" }

[[links]]
subnet  = ["10.0.1.0/24", "2001:db8:1::/64"]
members = ["pc1", "r1"]

[[links]]
subnet  = ["10.0.2.0/24", "2001:db8:2::/64"]
members = ["r1", "pc2"]
```

```
$ networking-lab up examples/demo.toml
$ networking-lab check examples/demo.toml
FROM \ TO  pc1  r1   pc2
pc1             4 6  4 6
r1         4 6       4 6
pc2        4 6  4 6
$ networking-lab packets examples/demo.toml pc1 ping -c1 pc2
    0.000 ms  pc1 → r1 → pc2  ICMPv6 echo request
    0.047 ms  pc2 → r1 → pc1  ICMPv6 echo reply
```

**New to IPv6?** [How networks mix IPv4 and IPv6](doc/ip-versions.md) explains it with labs to run.
**Want to practise?** [The exercises](doc/exercises.md) are eighteen things to break and mend.
**Learning for an exam?** [What you can practise here](doc/exam-practice.md), and what you cannot.

## Build and install

On Debian 13, Ubuntu 24.04 and Fedora 45, or newer, `scripts/install.sh` installs the packages built from
the latest `main`: the command line, and the GNOME application among your other applications. It needs
the [GitHub CLI](https://cli.github.com), logged in. There are no releases yet.

To build it yourself, you need

- Linux. macOS is meant to work, but no lab has been run there yet.
- [Rust](https://rustup.rs), through rustup, which installs the version in `rust-toolchain.toml`
- podman, or docker 28 or later. Rootless podman works and needs no socket or service.

On Debian, Ubuntu and Fedora, `scripts/install-deps.sh` installs all of it, and what the GNOME
application needs. It asks before it changes anything, and leaves a Rust you already have alone.

```sh
git clone https://github.com/fwilhe2/networking-lab
cd networking-lab
cargo install --locked --path cli
```

That puts `networking-lab` in `~/.cargo/bin`. To try it without installing, write
`cargo run -- COMMAND` instead of `networking-lab COMMAND`. `cargo uninstall networking-lab-cli` removes it.

The first `up` downloads the images the nodes run. They are Debian stable with networking tools, and
[FRR](https://frrouting.org) on routers and [Caddy](https://caddyserver.com) on servers, for amd64 and arm64.
They are rebuilt every week for Debian's security updates;
`podman pull ghcr.io/fwilhe2/networking-lab-router:trixie` (or `-base`, `-server`) gets the newest.
`networking-lab build` builds them on your machine instead, which takes a few minutes, and labs then use those.

### The GNOME application

It needs GTK 4.12, libadwaita 1.5 and VTE 0.76, with their development packages to build it:
`scripts/install-deps.sh` installs them, or `gtk4-devel libadwaita-devel vte291-gtk4-devel` on Fedora
and `libgtk-4-dev libadwaita-1-dev libvte-2.91-gtk4-dev` on Debian and Ubuntu.

```sh
scripts/run.sh                          # build it and open a sample network
scripts/run.sh gtk examples/demo.toml   # or a file of your own
```

`cargo install --locked --path ui_gtk` puts `networking-lab-gtk` in `~/.cargo/bin`, for
`networking-lab-gtk FILE` from anywhere.

Drag from the dot on a node to pull a cable, press Start, and double-click a node for a terminal. Press W to
watch packets. Both programs work on the same files and the same labs, at the same time.
[`doc/shells/gtk.md`](doc/shells/gtk.md) has the rest.

## Your first lab

Draw two hosts with a router between them. Subnets and addresses are picked for you:

```sh
networking-lab new my.toml
networking-lab add my.toml pc1
networking-lab add my.toml pc2
networking-lab add my.toml r1 --kind router
networking-lab connect my.toml pc1 r1
networking-lab connect my.toml r1 pc2
networking-lab plan my.toml            # addresses, routes, and anything wrong
```

`my.toml` is a plain text file. Edit it by hand whenever that is easier; the commands keep your comments.

Run it, and look around:

```sh
networking-lab up my.toml
networking-lab check my.toml           # does everyone reach everyone?
networking-lab status my.toml
networking-lab path my.toml pc1 pc2    # which way packets go, and why they stop if they do
networking-lab packets my.toml --layers pc1 ping -c1 pc2   # the packets a command sends, layer by layer
networking-lab exec my.toml pc1        # a shell on the host
networking-lab exec my.toml r1         # vtysh, FRR's own command line, on the router
```

Remove it:

```sh
networking-lab down my.toml
```

More to start from in [`examples/`](examples): `demo`, `ospf` (routers that find their own routes),
`ring` (two ways to the same server, so that one can break), `two-protocols` (OSPF and RIP disagree),
`vlans` (two switches, two VLANs and a router between them), `dhcp` (hosts that ask for their addresses),
`two-gateways` (a second router takes over), `firewall` (an access list and NAT), `old-and-new` (IPv4-only
and IPv6-only hosts), `ipv6-core` (IPv4 across an IPv6-only link) and `internet` (a way out).
`company` puts much of this together: an office, a server room, a DMZ, and a firewall between them.
`two-sites` joins two networks by a tunnel, over a provider who knows neither.

## Commands

| To | Run |
|---|---|
| draw | `new`, `add`, `connect`, `set`, `set-link`, `move`, `attach`, `detach`, `rename`, `remove`, `disconnect` |
| take it back | `undo`, `redo`, with the same `--session FILE` on every edit |
| see what it means | `plan`, `files`, `render` |
| run it | `up`, `status`, `check`, `watch`, `down`, `build` |
| see which way packets go | `path` |
| see the packets, and their layers | `packets` |
| break it, and mend it | `unplug`, `plug` |
| look inside | `exec`, `logs`, `inspect` |
| see what was done | `log` |

`networking-lab COMMAND --help` explains each. [`examples/sample.sh`](examples/sample.sh) uses all of them.

- **The engine** is the first of podman and docker that answers. Choose with `--engine docker`, or set
  `NETWORKING_LAB_ENGINE`.
- **`up` prints every engine command it runs.** `render` prints them as a script that does the same by
  hand, and `status` recognises a lab started that way.
- **`up` never changes a node that is running.** If you changed the topology, it says what differs, and
  what to run: `up FILE --recreate NODE` makes that node again, and `--prune` removes what you took out.
- **Nodes know each other by name:** `ping pc2` works from everywhere in the lab. The names are in
  `/etc/hosts`, on lines that end in `# lab`, and `up` keeps those up to date.
- **Labs are closed off** from the internet and your own network, except through a link with
  `external = true`.
- **`--format json`** makes the output readable for programs.

### The topology file

| In `[nodes]` | |
|---|---|
| `kind` | `"host"`, `"router"`, `"switch"`, or `"server"`: a host that answers on port 80 |
| `ip` | `"ipv4"` or `"ipv6"`, for a node that speaks only one |
| `routing` | `"ospf"`, for routers that find their own routes |
| `dhcp` | `"client"`, for a host that asks for its addresses, or `"server"`, for the router that hands out the planned ones |
| `routes` | `["10.0.3.0/24 via 10.0.2.2"]`; the next hop of an IPv4 route may be IPv6 |
| `gateway` | an address, or one per version; otherwise the first router on the node's links |
| `image` | any image with `ip` and a shell, and FRR if it runs OSPF. A server with an image of your own gets no Caddyfile |
| `run` | `"nft -f /etc/nftables.conf"`, or a list: commands for the node's shell once it is up |
| `priority` | on a switch, for the spanning tree: the lowest becomes the root |
| `files` | `{ "/etc/frr/frr.conf" = "…" }`; replaces a generated file, such as a server's `/etc/caddy/Caddyfile` |

| In `[[links]]` | |
|---|---|
| `subnet` | one, or one per version |
| `members` | `["pc1", "r1"]`, or `{ pc1 = "auto", r1 = ["10.0.1.1", "2001:db8:1::1"] }` |
| `name`, `kind` | optional; two members make a `"cable"`, more a `"segment"` |
| `vlan` | on a switch, the VLAN of frames without a tag |
| `vlans` | `[10, 20]` makes it a trunk, which carries these with a tag. A router gets a leg in each |
| `external` | `true` connects it to the outside |

`[images]` sets the image for a whole kind: `router = "my-frr:1"`.

## Develop

```sh
cargo build                                                   # target/debug/networking-lab
scripts/check.sh                                              # format, lints, tests; no engine needed
NETWORKING_LAB_TEST_ENGINE=podman cargo test --test engine    # real labs
```

[`doc/design.md`](doc/design.md) has the reasons and the known gaps, and
[`issues/`](issues) what is still to do, one file each.

## License

The code is GPL-3.0-or-later. What is in `examples/` is MIT, so a lab you start from one is yours and owes
only a credit. Texts and pictures are CC-BY-4.0. `networking-lab licences` shows what the programs are built
from, and [doc/third-party.md](doc/third-party.md) how that is kept in check.

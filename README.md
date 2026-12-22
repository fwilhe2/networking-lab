# Networking Lab

Draw a network of hosts and routers, run it in containers, and look inside. IPv4 and IPv6 are equal
citizens.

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
```

For now this is a command line program. It is being rebuilt from a GNOME application so that several
native interfaces can share one core. The last version of that application is commit `461369f`.

**New to IPv6?** [How networks mix IPv4 and IPv6](doc/ip-versions.md) explains it with labs to run.

## Install

You need [Rust](https://rustup.rs), and podman or docker (28 or later).

```sh
cargo install --path cli
```

The first `up` builds the images the nodes run, which takes a few minutes. They are Debian stable with
networking tools, and [FRR](https://frrouting.org) on routers.

## Use

| To | Run |
|---|---|
| draw | `new`, `add`, `connect`, `set`, `set-link`, `attach`, `detach`, `rename`, `remove`, `disconnect` |
| take it back | `undo`, `redo`, with `--session FILE` on every edit |
| see what it means | `plan`, `files`, `render` |
| run it | `up`, `status`, `check`, `watch`, `down` |
| look inside | `exec`, `logs`, `inspect` |
| see what was done | `log` |

`networking-lab COMMAND --help` explains each. [`examples/sample.sh`](examples/sample.sh) uses all of them.

- **`exec LAB NODE`** opens a shell on a host, and `vtysh`, a Cisco-like command line, on a router.
- **`up` prints every engine command it runs.** `render` prints them as a script that does the same by
  hand. `status` recognises a lab started that way.
- **`up` never changes a node that is running.** If you changed the topology, it says what differs, and
  `up FILE --recreate NODE` makes that node again.
- **Labs are closed off** from the internet and your own network, except through a link with
  `external = true`.

### The topology file

| In `[nodes]` | |
|---|---|
| `kind` | `"host"` or `"router"` |
| `ip` | `"ipv4"` or `"ipv6"`, for a node that speaks only one |
| `routing` | `"ospf"`, for routers that find their own routes |
| `routes` | `["10.0.3.0/24 via 10.0.2.2"]`; the next hop of an IPv4 route may be IPv6 |
| `gateway` | an address, or one per version; otherwise the first router on the node's links |
| `image` | any image with `ip` and a shell, and FRR if it runs OSPF |
| `files` | `{ "/etc/frr/frr.conf" = "…" }`; replaces a generated file |

| In `[[links]]` | |
|---|---|
| `subnet` | one, or one per version |
| `members` | `["pc1", "r1"]`, or `{ pc1 = "auto", r1 = ["10.0.1.1", "2001:db8:1::1"] }` |
| `name`, `kind` | optional; two members make a `"cable"`, more a `"segment"` |
| `external` | `true` connects it to the outside |

`[images]` sets the image for a whole kind: `router = "my-frr:1"`.

## Develop

```sh
scripts/check.sh                                              # format, lints, tests; no engine needed
NETWORKING_LAB_TEST_ENGINE=podman cargo test --test engine    # real labs
```

[`doc/design.md`](doc/design.md) has the reasons and the known gaps.

## License

GPL-3.0-or-later.

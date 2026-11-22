# netlab: the Python prototype

A hackable sketch of the design in [`../REBUILD.md`](../REBUILD.md), to get a feel for it before
the Rust implementation. Python ≥ 3.11, **standard library only**, no install step.

```sh
./netlab-cli plan   examples/demo.toml    # what the topology means
./netlab-cli render examples/demo.toml    # the engine commands, as a shell script
./netlab-cli up     examples/demo.toml    # run them (builds netlab-base the first time)
./netlab-cli status examples/demo.toml    # what the engine reports, and drift from the plan
./netlab-cli exec   pc1                   # bash on pc1; or: exec pc1 ping 10.0.2.2
./netlab-cli inspect r1                   # the engine's raw inspect JSON
./netlab-cli log                          # every engine call netlab made
./netlab-cli down   examples/demo.toml    # remove what carries the lab's label, after asking
```

`--engine podman|docker|nerdctl` (or `NETLAB_ENGINE`) picks the engine; otherwise it is the
first that answers. `-v` also prints the read-only calls.

## Layout

The same split the Rust version will have:

| File | Does | May do I/O |
|---|---|---|
| `netlab/model.py` | topology, validation, address allocation, the plan | no |
| `netlab/render.py` | plan → engine commands; engine-specific diagnostics | no |
| `netlab/engine.py` | finding an engine, running it, the command log, per-engine quirks | yes |
| `netlab/lab.py` | apply, observe (labels + `inspect`), drift, remove | yes |
| `netlab/cli.py` | the commands above | yes |
| `images/base/Containerfile` | `netlab-base:trixie`: Debian stable plus networking tools | — |
| `examples/*.toml` | `demo` (pc1 — r1 — pc2), `two-routers` (a switch, a router chain, static routes) | — |

## A topology

```toml
name = "demo"

[nodes]
pc1 = { kind = "host" }
r1  = { kind = "router", routes = ["10.0.3.0/24 via 10.0.2.2"] }   # routes optional
pc2 = { kind = "host", image = "my-debian:latest" }                # image optional

[[links]]                                  # two members: a cable, named pc1-r1
subnet  = "10.0.1.0/24"
members = ["pc1", "r1"]                    # addresses allocated: routers first, from .1

[[links]]
name    = "office"
kind    = "segment"                        # a switch, any number of members
subnet  = "10.0.2.0/24"
members = { r1 = "10.0.2.1", pc2 = "auto" }

[images]                                   # override the default image per kind
router = "netlab-base:trixie"
```

A host with no `gateway` gets a default route through the first router on its links. A router
gets `net.ipv4.ip_forward=1`.

## Tests

```sh
python3 -m unittest                                        # the pure half, milliseconds
NETLAB_INTEGRATION=podman python3 -m unittest tests.test_lab  # up, ping, isolation, down
NETLAB_INTEGRATION=docker python3 -m unittest tests.test_lab
```

## What it does, against the principles in REBUILD.md

- **The artifact is runnable by hand.** `render` prints exactly what `up` runs; `render > up.sh &&
  sh up.sh` builds the same lab, and `status` then adopts it.
- **Every engine call is visible**, printed as it runs and appended to
  `~/.local/state/netlab/commands.jsonl` (`netlab log`).
- **State comes from the engine:** `ps`/`network ls` filtered by the lab label, then `inspect`.
  There is no state file.
- **Not taking ownership:** `up` adopts labelled objects as they are and reports drift rather than
  repairing it. It refuses to touch a same-named container without the label. `down` lists what it
  will remove and asks.
- **Isolated:** networks are `--internal`, so a lab cannot reach the host's networks or the internet.

## What the prototype has taught so far

Verified on podman 6.2 (rootless) and docker 29.9 (rootful):

1. **Rootless podman needs no socket** once compose is out of the picture. The whole
   `podman.socket` problem in the current app came from `podman compose` delegating to
   docker-compose.
2. **`--internal` networks install no default route** on either engine, so the routes from the plan
   are the only ones a container has. There is no engine route to remove.
3. **Interfaces are eth0, eth1, … in attach order** (`create --network`, then `network connect`
   before `start`) on both engines. FRR config can rely on that.
4. **The engine gateway can live at the top of the subnet** (`--gateway .254`), which leaves .1 for
   routers. Its cost is one address per network, which rules out /31 and /30 cables. That is an
   engine limit, reported by `render.py`. The core allows /31.
5. **Dialect differences found:** `docker build` ignores `Containerfile` unless given `-f`. Network
   `inspect` says `Name` on docker and `name` on podman. Container names carry a leading `/` on
   docker. A stopped podman container reports an empty address. nerdctl is untested; its lack of
   `network connect` is noted in `engine.QUIRKS` *(verify)*.
6. **The image** is 389 MB with the full tool list. It is built separately for each engine, because
   podman and docker do not share an image store, so the first `up` on each engine builds once.

## Not in the prototype yet

FRR and the router, server, LDAP and client images (phase 2); `create` → `cp` → `start` for config
files; push observation through `events`; foreign containers in `status`; nerdctl; anything
graphical.

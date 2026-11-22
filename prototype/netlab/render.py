"""Plan → engine commands, in the docker CLI dialect. Pure: builds argument lists, runs nothing.

The output is the artifact (REBUILD.md §3.1): `netlab render` prints it as a shell script
you can read, edit and run without this program. `netlab up` runs the same steps.

What this file knows about engines, and where it was learned:

- Networks are `--internal`: no NAT, no route out, so a lab is isolated from the host's
  networks and the internet. On an internal network neither podman nor docker installs a
  default route (checked on podman 6.2 and docker 29.9), so the routes the plan asks for are
  the only ones a container has.
- Every engine network takes one address for its gateway. It goes at the *top* of the
  subnet (`--gateway`), leaving .1 for routers. That is an engine constraint, so it is a
  diagnostic here, never a rule in model.py.
- Interfaces are named eth0, eth1, … in attach order: the first network at `create`, the rest
  by `network connect` before `start`. Same on both engines (checked). FRR config will
  depend on that order, so it is kept explicit rather than left to the engine.
"""

from __future__ import annotations

import shlex
from dataclasses import dataclass
from ipaddress import IPv4Address, IPv4Network

from .model import Diagnostic, Plan, PlanNode

LABEL = "io.github.fwilhe2.netlab"
LABEL_LAB = f"{LABEL}.lab"
LABEL_NODE = f"{LABEL}.node"
LABEL_LINK = f"{LABEL}.link"
LABEL_KIND = f"{LABEL}.kind"


def container_name(lab: str, node: str) -> str:
    return f"{lab}-{node}"


def network_name(lab: str, link: str) -> str:
    return f"{lab}-{link}"


def engine_gateway(subnet: IPv4Network) -> IPv4Address:
    return subnet.broadcast_address - 1


@dataclass
class Step:
    args: list[str]  # engine arguments, without the program
    why: str
    creates: tuple[str, str] | None = None  # ("network"|"container", name)
    container: str | None = None  # the container this step configures


def diagnostics(plan: Plan, quirks: dict[str, object]) -> list[Diagnostic]:
    """What engine networks cannot do, reported against this plan."""
    out = []
    for net in plan.networks:
        gw = engine_gateway(net.subnet)
        members = [n for n in plan.nodes if any(i.link == net.name for i in n.interfaces)]
        if net.subnet.prefixlen > 30:
            out.append(Diagnostic("error", f"{net.name}: engine networks need a gateway address, so /{net.subnet.prefixlen} is too small — use /29 or larger"))
            continue
        for n in members:
            for i in n.interfaces:
                if i.link == net.name and i.address == gw:
                    out.append(Diagnostic("error", f"{n.name}: {i.address} on {net.name} is the engine's gateway address — pick another"))
    if not quirks.get("network_connect", True):
        for n in plan.nodes:
            if len(n.interfaces) > 1:
                out.append(Diagnostic("error", f"{n.name}: this engine cannot attach a container to a second network"))
    return out


def render(plan: Plan) -> list[Step]:
    lab = plan.lab
    steps: list[Step] = []

    for net in plan.networks:
        name = network_name(lab, net.name)
        steps.append(Step(
            ["network", "create", "--internal",
             "--subnet", str(net.subnet),
             "--gateway", str(engine_gateway(net.subnet)),
             "--label", f"{LABEL_LAB}={lab}",
             "--label", f"{LABEL_LINK}={net.name}",
             "--label", f"{LABEL_KIND}={net.kind}",
             name],
            f"{net.kind} {net.name}: {net.subnet}",
            creates=("network", name),
        ))

    for node in plan.nodes:
        steps.extend(_node_steps(lab, node))

    return steps


def _node_steps(lab: str, node: PlanNode) -> list[Step]:
    c = container_name(lab, node.name)
    steps = []

    create = ["create", "--name", c, "--hostname", node.name,
              "--label", f"{LABEL_LAB}={lab}",
              "--label", f"{LABEL_NODE}={node.name}",
              "--label", f"{LABEL_KIND}={node.kind}",
              # --init: a real PID 1 that forwards SIGTERM, so stop does not wait 10s.
              "--init",
              # NET_ADMIN: routes, addresses, nftables. NET_RAW: ping, tcpdump, arping.
              "--cap-add", "NET_ADMIN", "--cap-add", "NET_RAW"]
    if node.forwarding:
        create += ["--sysctl", "net.ipv4.ip_forward=1"]
    if node.interfaces:
        first = node.interfaces[0]
        create += ["--network", network_name(lab, first.link), "--ip", str(first.address)]
    else:
        create += ["--network", "none"]
    create += [node.image]
    steps.append(Step(create, f"{node.kind} {node.name}", creates=("container", c)))

    for i, iface in enumerate(node.interfaces[1:], start=1):
        steps.append(Step(
            ["network", "connect", "--ip", str(iface.address), network_name(lab, iface.link), c],
            f"{node.name} eth{i}: {iface}",
            container=c,
        ))

    steps.append(Step(["start", c], f"start {node.name}", container=c))

    for r in node.routes:
        steps.append(Step(
            ["exec", c, "ip", "route", "replace", r.dest, "via", str(r.via)],
            f"{node.name}: route {r}",
            container=c,
        ))
    return steps


def script(steps: list[Step], program: str) -> str:
    """The steps as a shell script — the same thing `up` runs, for reading or running by hand."""
    lines = ["#!/bin/sh", "# Generated by netlab. Runs the same steps as `netlab up`.", "set -e", ""]
    for s in steps:
        lines.append(f"# {s.why}")
        lines.append(_wrap([program, *s.args]))
        lines.append("")
    return "\n".join(lines)


def _wrap(argv: list[str]) -> str:
    """One flag per line once a command gets long, so the script reads like a config."""
    line = shlex.join(argv)
    if len(line) <= 100:
        return line
    out, cur = [], []
    for a in argv:
        if a.startswith("--") and cur:
            out.append(shlex.join(cur))
            cur = []
        cur.append(a)
    out.append(shlex.join(cur))
    return " \\\n    ".join(out)

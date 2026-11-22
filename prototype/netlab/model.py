"""Topology, validation and plan. Pure: nothing here runs a process or touches the disk.

This is the file the Rust core will replace. It knows about hosts, routers, links and
addresses — and nothing about any container engine. The engine's own constraints (a gateway
address, a minimum subnet size) are reported by `render.py`, not enforced here.

Two link kinds, kept separate on purpose (REBUILD.md §4.1): a *cable* joins exactly two
interfaces, a *segment* is a switch with any number of members. Engine networks render both
the same way today; app-owned wiring and Kubernetes will not.
"""

from __future__ import annotations

import ipaddress
import re
import tomllib
from dataclasses import dataclass, field
from ipaddress import IPv4Address, IPv4Network

KINDS = ("host", "router")

# Images are data. Debian stable, never Alpine (REBUILD.md §5.5). A topology can override
# these per kind in an [images] table, and any node can name its own `image`.
DEFAULT_IMAGES = {
    "host": "netlab-base:trixie",
    "router": "netlab-base:trixie",
}

NAME_RE = re.compile(r"^[a-z][a-z0-9-]{0,30}$")


class TopologyError(Exception):
    """The file cannot be read as a topology at all (as opposed to a Diagnostic)."""


@dataclass(frozen=True)
class Diagnostic:
    level: str  # "error" blocks a plan, "warning" does not
    message: str

    def __str__(self) -> str:
        return f"{self.level}: {self.message}"


# --- the topology, as written ------------------------------------------------------------


@dataclass
class Member:
    node: str
    address: IPv4Address | None  # None: allocate one


@dataclass
class Link:
    name: str
    kind: str  # "cable" | "segment"
    subnet: IPv4Network
    members: list[Member]


@dataclass
class Route:
    dest: str  # "default" or a CIDR
    via: IPv4Address

    def __str__(self) -> str:
        return f"{self.dest} via {self.via}"


@dataclass
class Node:
    name: str
    kind: str
    image: str
    gateway: IPv4Address | None = None
    routes: list[Route] = field(default_factory=list)


@dataclass
class Topology:
    name: str
    nodes: dict[str, Node]
    links: list[Link]


def load(text: str) -> Topology:
    """Parse a TOML topology. Structural problems raise; semantic ones are diagnostics."""
    try:
        raw = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        raise TopologyError(f"not valid TOML: {e}") from e

    name = raw.get("name")
    if not isinstance(name, str) or not NAME_RE.match(name):
        raise TopologyError("`name` must be a lowercase name like \"demo\"")

    images = dict(DEFAULT_IMAGES)
    images.update(raw.get("images", {}))

    nodes: dict[str, Node] = {}
    for node_name, spec in raw.get("nodes", {}).items():
        if not isinstance(spec, dict):
            raise TopologyError(f"node {node_name}: expected a table like {{ kind = \"host\" }}")
        kind = spec.get("kind", "host")
        if kind not in KINDS:
            raise TopologyError(f"node {node_name}: kind must be one of {', '.join(KINDS)}")
        nodes[node_name] = Node(
            name=node_name,
            kind=kind,
            image=spec.get("image", images[kind]),
            gateway=_addr(spec["gateway"], f"node {node_name} gateway") if "gateway" in spec else None,
            routes=[_route(r, node_name) for r in spec.get("routes", [])],
        )

    links = []
    for i, spec in enumerate(raw.get("links", []), start=1):
        links.append(_link(spec, i))

    return Topology(name=name, nodes=nodes, links=links)


def _addr(value: object, what: str) -> IPv4Address:
    try:
        return IPv4Address(str(value))
    except ValueError as e:
        raise TopologyError(f"{what}: {e}") from e


def _route(text: object, node: str) -> Route:
    # "10.0.3.0/24 via 10.0.2.2" — the same words `ip route` uses.
    parts = str(text).split()
    if len(parts) != 3 or parts[1] != "via":
        raise TopologyError(f"node {node}: route {text!r} should look like \"10.0.3.0/24 via 10.0.2.2\"")
    dest = parts[0]
    if dest != "default":
        try:
            dest = str(IPv4Network(dest))
        except ValueError as e:
            raise TopologyError(f"node {node}: route {text!r}: {e}") from e
    return Route(dest, _addr(parts[2], f"node {node} route"))


def _link(spec: dict, index: int) -> Link:
    where = f"link {spec.get('name', index)}"
    try:
        subnet = IPv4Network(spec["subnet"])
    except KeyError:
        raise TopologyError(f"{where}: needs a subnet") from None
    except ValueError as e:
        raise TopologyError(f"{where}: {e}") from e

    raw_members = spec.get("members", [])
    if isinstance(raw_members, list):  # ["pc1", "r1"]: allocate every address
        members = [Member(str(m), None) for m in raw_members]
    elif isinstance(raw_members, dict):  # { pc1 = "auto", r1 = "10.0.1.1" }
        members = [
            Member(n, None if a == "auto" else _addr(a, f"{where} member {n}"))
            for n, a in raw_members.items()
        ]
    else:
        raise TopologyError(f"{where}: members must be a list or a table")

    kind = spec.get("kind", "cable" if len(members) == 2 else "segment")
    if kind not in ("cable", "segment"):
        raise TopologyError(f"{where}: kind must be cable or segment")

    if "name" in spec:
        name = spec["name"]
    elif kind == "cable" and len(members) == 2:
        name = f"{members[0].node}-{members[1].node}"
    else:
        name = f"lan{index}"
    return Link(name=name, kind=kind, subnet=subnet, members=members)


# --- validation --------------------------------------------------------------------------


def validate(topo: Topology) -> list[Diagnostic]:
    out: list[Diagnostic] = []

    def err(msg: str) -> None:
        out.append(Diagnostic("error", msg))

    def warn(msg: str) -> None:
        out.append(Diagnostic("warning", msg))

    for name in topo.nodes:
        if not NAME_RE.match(name):
            err(f"node name {name!r}: use lowercase letters, digits and '-'")

    seen_links: set[str] = set()
    for link in topo.links:
        if link.name in seen_links:
            err(f"two links are called {link.name}")
        seen_links.add(link.name)
        if not NAME_RE.match(link.name):
            err(f"link name {link.name!r}: use lowercase letters, digits and '-'")
        if link.kind == "cable" and len(link.members) != 2:
            err(f"{link.name}: a cable joins exactly two nodes, this one has {len(link.members)}")
        if len(link.members) < 2:
            warn(f"{link.name} has fewer than two members")

        names = [m.node for m in link.members]
        for n in set(names):
            if n not in topo.nodes:
                err(f"{link.name}: no node called {n}")
            if names.count(n) > 1:
                err(f"{link.name}: {n} is attached twice")

        explicit = [m.address for m in link.members if m.address is not None]
        for a in explicit:
            if a not in link.subnet:
                err(f"{link.name}: {a} is not in {link.subnet}")
            elif link.subnet.prefixlen < 31 and a in (link.subnet.network_address, link.subnet.broadcast_address):
                err(f"{link.name}: {a} is the network or broadcast address of {link.subnet}")
        for a in set(explicit):
            if explicit.count(a) > 1:
                err(f"{link.name}: {a} is used twice")

    for i, a in enumerate(topo.links):
        for b in topo.links[i + 1 :]:
            if a.subnet.overlaps(b.subnet):
                err(f"{a.name} ({a.subnet}) overlaps {b.name} ({b.subnet})")

    linked = {m.node for link in topo.links for m in link.members}
    for name in topo.nodes:
        if name not in linked:
            warn(f"{name} is not connected to anything")

    return out


# --- the plan: everything an engine needs, nothing about any engine ----------------------


@dataclass(frozen=True)
class PlanInterface:
    link: str
    address: IPv4Address
    prefixlen: int

    def __str__(self) -> str:
        return f"{self.address}/{self.prefixlen} on {self.link}"


@dataclass
class PlanNode:
    name: str
    kind: str
    image: str
    forwarding: bool
    interfaces: list[PlanInterface]
    routes: list[Route]  # a "default" route, if any, comes first


@dataclass
class PlanNetwork:
    name: str
    kind: str
    subnet: IPv4Network


@dataclass
class Plan:
    lab: str
    networks: list[PlanNetwork]
    nodes: list[PlanNode]
    diagnostics: list[Diagnostic]

    @property
    def ok(self) -> bool:
        return not any(d.level == "error" for d in self.diagnostics)

    def node(self, name: str) -> PlanNode:
        return next(n for n in self.nodes if n.name == name)


def plan(topo: Topology) -> Plan:
    """Allocate addresses and routes. A plan with errors has no nodes or networks."""
    diags = validate(topo)
    if any(d.level == "error" for d in diags):
        return Plan(topo.name, [], [], diags)

    # Allocation: in each link, routers first, then hosts, each in the order written,
    # from the bottom of the subnet up, skipping addresses written explicitly. The engine's
    # gateway lives at the *top* (render.py), so routers get the .1 people expect.
    addresses: dict[tuple[str, str], IPv4Address] = {}
    for link in topo.links:
        taken = {m.address for m in link.members if m.address is not None}
        free = (a for a in _usable(link.subnet) if a not in taken)
        order = sorted(link.members, key=lambda m: topo.nodes[m.node].kind != "router")
        for m in order:
            if m.address is not None:
                addresses[(link.name, m.node)] = m.address
                continue
            a = next(free, None)
            if a is None:
                diags.append(Diagnostic("error", f"{link.name}: {link.subnet} has no address left for {m.node}"))
                continue
            addresses[(link.name, m.node)] = a
    if any(d.level == "error" for d in diags):
        return Plan(topo.name, [], [], diags)

    nodes = []
    for node in topo.nodes.values():
        ifaces = [
            PlanInterface(link.name, addresses[(link.name, node.name)], link.subnet.prefixlen)
            for link in topo.links
            if any(m.node == node.name for m in link.members)
        ]
        connected = [IPv4Network(f"{i.address}/{i.prefixlen}", strict=False) for i in ifaces]

        routes = list(node.routes)
        gateway = node.gateway
        if gateway is None and node.kind == "host" and not any(r.dest == "default" for r in routes):
            gateway = _first_router_on_links(topo, node.name, addresses)
            if gateway is None and ifaces:
                diags.append(Diagnostic("warning", f"{node.name} has no router on its links — it can only reach its own subnets"))
        if gateway is not None:
            routes.insert(0, Route("default", gateway))

        for r in routes:
            if not any(r.via in net for net in connected):
                diags.append(Diagnostic("error", f"{node.name}: {r} — {r.via} is not on any of its links"))

        nodes.append(PlanNode(node.name, node.kind, node.image, node.kind == "router", ifaces, routes))

    networks = [PlanNetwork(l.name, l.kind, l.subnet) for l in topo.links]
    if any(d.level == "error" for d in diags):
        return Plan(topo.name, [], [], diags)
    return Plan(topo.name, networks, nodes, diags)


def _usable(subnet: IPv4Network):
    return subnet.hosts() if subnet.prefixlen < 31 else iter(subnet)


def _first_router_on_links(topo: Topology, node: str, addresses) -> IPv4Address | None:
    for link in topo.links:
        if any(m.node == node for m in link.members):
            for m in link.members:
                if topo.nodes[m.node].kind == "router":
                    return addresses[(link.name, m.node)]
    return None

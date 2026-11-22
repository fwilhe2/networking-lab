"""Applying a plan, and reading back what is actually there.

State always comes from the engine (`ps`/`network ls` filtered by label, then `inspect`),
never from what this program believes it did (REBUILD.md §3.2). That is what makes these
work without any state file of our own:

- a lab started by an earlier run, or by the rendered script run by hand, is adopted;
- a container that died, or that someone changed, is reported as it is;
- `down` removes exactly what carries the lab's label — and nothing that does not.
"""

from __future__ import annotations

import json
import sys
from dataclasses import dataclass, field
from pathlib import Path

from .engine import TIMEOUT_SLOW, Engine, EngineError
from .model import Plan
from .render import LABEL_LAB, LABEL_LINK, LABEL_NODE, Step, container_name

IMAGES_DIR = Path(__file__).resolve().parent.parent / "images"

# Our own images and the directory holding each one's Containerfile. Anything not listed is
# somebody else's image and is left to `create` to pull.
BUILDABLE = {"netlab-base:trixie": "base"}


@dataclass
class Container:
    name: str
    id: str
    node: str
    lab: str
    status: str  # the engine's own words
    exit_code: int
    image: str
    networks: dict[str, str]  # network name → address
    raw: dict = field(repr=False)


@dataclass
class Network:
    name: str
    link: str
    lab: str
    subnet: str
    raw: dict = field(repr=False)


@dataclass
class Observed:
    containers: list[Container]
    networks: list[Network]

    def labs(self) -> list[str]:
        return sorted({c.lab for c in self.containers} | {n.lab for n in self.networks})


def observe(engine: Engine, lab: str | None = None) -> Observed:
    """Everything carrying a netlab label (of one lab, or of all)."""
    selector = f"label={LABEL_LAB}={lab}" if lab else f"label={LABEL_LAB}"

    ids = engine.read(["ps", "-a", "-q", "--no-trunc", "--filter", selector]).stdout.split()
    containers = [_container(r) for r in _inspect(engine, ["container", "inspect"], ids)]

    ids = engine.read(["network", "ls", "-q", "--filter", selector]).stdout.split()
    networks = [_network(r) for r in _inspect(engine, ["network", "inspect"], ids)]

    return Observed(containers, networks)


def _inspect(engine: Engine, sub: list[str], ids: list[str]) -> list[dict]:
    if not ids:
        return []
    return json.loads(engine.read([*sub, *ids]).stdout or "[]")


def _get(d: dict, *keys: str, default=None):
    # podman and docker agree on most of `inspect`, but not on case everywhere:
    # docker's network inspect says "Name", podman's says "name".
    for k in keys:
        if k in d:
            return d[k]
    return default


def _container(r: dict) -> Container:
    labels = r.get("Config", {}).get("Labels") or {}
    state = r.get("State", {})
    nets = r.get("NetworkSettings", {}).get("Networks") or {}
    return Container(
        name=r.get("Name", "").lstrip("/"),  # docker prefixes a slash, podman does not
        id=r.get("Id", "")[:12],
        node=labels.get(LABEL_NODE, ""),
        lab=labels.get(LABEL_LAB, ""),
        status=state.get("Status", "?"),
        exit_code=state.get("ExitCode", 0),
        image=r.get("Config", {}).get("Image", ""),
        networks={n: v.get("IPAddress", "") for n, v in nets.items()},
        raw=r,
    )


def _network(r: dict) -> Network:
    labels = _get(r, "Labels", "labels", default={}) or {}
    subnets = _get(r, "subnets", default=None)
    if subnets:  # podman
        subnet = subnets[0].get("subnet", "")
    else:  # docker
        cfg = (r.get("IPAM") or {}).get("Config") or [{}]
        subnet = cfg[0].get("Subnet", "")
    return Network(
        name=_get(r, "Name", "name", default=""),
        link=labels.get(LABEL_LINK, ""),
        lab=labels.get(LABEL_LAB, ""),
        subnet=subnet,
        raw=r,
    )


def ensure_images(engine: Engine, plan: Plan) -> None:
    for image in sorted({n.image for n in plan.nodes}):
        if image in BUILDABLE and not engine.exists("image", image):
            print(f"# {image} is not built for {engine.name} yet — building it (a few minutes, once)", file=sys.stderr)
            build(engine, image)


def build(engine: Engine, image: str) -> None:
    context = IMAGES_DIR / BUILDABLE[image]
    # -f always: podman finds a Containerfile by itself, docker only looks for a Dockerfile.
    engine.run(["build", "-t", image, "-f", str(context / "Containerfile"), str(context)],
               timeout=TIMEOUT_SLOW, stream=True)


def apply(engine: Engine, plan: Plan, steps: list[Step]) -> None:
    """Run the steps, adopting what already exists and refusing what is not ours."""
    seen = observe(engine, plan.lab)
    ours = {("container", c.name) for c in seen.containers} | {("network", n.name) for n in seen.networks}
    adopted: set[str] = set()

    for step in steps:
        if step.creates:
            if step.creates in ours:
                kind, name = step.creates
                print(f"# {kind} {name} already exists and belongs to {plan.lab} — keeping it", file=sys.stderr)
                if kind == "container":
                    adopted.add(name)
                continue
            if engine.exists(*step.creates):
                kind, name = step.creates
                raise EngineError(
                    f"a {kind} called {name} exists but has no {LABEL_LAB}={plan.lab} label — "
                    "it is not part of this lab, so it is left alone. Rename or remove it yourself."
                )
        elif step.container in adopted and step.args[0] == "network":
            continue  # an adopted container keeps the networks it has; status shows drift
        engine.run(step.args)


@dataclass
class Drift:
    node: str
    message: str


def drift(plan: Plan, seen: Observed) -> list[Drift]:
    """Where the engine's reality differs from the plan. Reported, never repaired."""
    out = []
    by_name = {c.name: c for c in seen.containers}
    planned = set()
    for node in plan.nodes:
        name = container_name(plan.lab, node.name)
        planned.add(name)
        c = by_name.get(name)
        if c is None:
            out.append(Drift(node.name, "planned, but no container"))
            continue
        if c.status != "running":
            out.append(Drift(node.name, f"{c.status} (exit {c.exit_code})"))
        if c.image != node.image and not c.image.endswith("/" + node.image):
            out.append(Drift(node.name, f"image is {c.image}, plan says {node.image}"))
        want = {f"{plan.lab}-{i.link}": str(i.address) for i in node.interfaces}
        for net, addr in want.items():
            got = c.networks.get(net)
            if got is None:
                out.append(Drift(node.name, f"not attached to {net}"))
            elif not got:
                pass  # a stopped container has no address to compare (podman reports "")
            elif got != addr:
                out.append(Drift(node.name, f"{net}: address is {got}, plan says {addr}"))
        for net in c.networks.keys() - want.keys():
            out.append(Drift(node.name, f"attached to {net}, which the plan does not have"))
    for c in seen.containers:
        if c.name not in planned:
            out.append(Drift(c.node or c.name, f"container {c.name} carries the lab label but is not in the plan"))
    return out


def resolve(engine: Engine, node: str, lab: str | None) -> Container:
    """A node name → its container, looked up by label so a bare `pc1` works."""
    seen = observe(engine, lab)
    matches = [c for c in seen.containers if c.node == node or c.name == node]
    if not matches:
        where = f" in lab {lab}" if lab else ""
        raise EngineError(f"no container for {node}{where}")
    if len(matches) > 1:
        labs = ", ".join(sorted({c.lab for c in matches}))
        raise EngineError(f"{node} exists in several labs ({labs}) — pass --lab")
    return matches[0]


def remove(engine: Engine, seen: Observed) -> None:
    for c in seen.containers:
        engine.run(["rm", "-f", c.name])
    for n in seen.networks:
        engine.run(["network", "rm", n.name])

"""The command line: the whole prototype is usable from here (REBUILD.md §3.3 — whatever a
window can do, the CLI can do).

    netlab plan    FILE           what the topology means: addresses, routes, diagnostics
    netlab render  FILE           the engine commands, as a shell script you could run yourself
    netlab up      FILE           run them (adopting what already exists)
    netlab status  [FILE]         what the engine reports; with FILE, where it differs from the plan
    netlab inspect NODE           the engine's raw inspect JSON, unchanged
    netlab exec    NODE [CMD…]    a shell (or CMD) inside a node
    netlab down    [FILE]         remove the lab's labelled containers and networks, after asking
    netlab log     [-n N]         the commands netlab ran, newest last
    netlab build   [IMAGE]        build one of the project's images

FILE defaults to ./netlab.toml. Without FILE, --lab names the lab; with neither, the one lab
that is running is used.
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import sys
from pathlib import Path

from . import engine as eng
from . import lab as labmod
from . import model, render


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="netlab", description=__doc__.split("\n\n")[0])
    p.add_argument("--engine", help="podman, docker, nerdctl, or a path (default: the first that answers; also NETLAB_ENGINE)")
    p.add_argument("--lab", help="lab name, when there is no topology file")
    p.add_argument("-v", "--verbose", action="store_true", help="also print the read-only engine calls")
    sub = p.add_subparsers(dest="cmd", required=True)

    for name in ("plan", "render", "up"):
        s = sub.add_parser(name)
        s.add_argument("file", nargs="?")
    sub.choices["up"].add_argument("--dry-run", action="store_true", help="print the commands, run nothing")

    s = sub.add_parser("status")
    s.add_argument("file", nargs="?")
    s = sub.add_parser("down")
    s.add_argument("file", nargs="?")
    s.add_argument("-y", "--yes", action="store_true", help="do not ask")
    s = sub.add_parser("inspect")
    s.add_argument("node")
    s = sub.add_parser("exec")
    s.add_argument("node")
    s.add_argument("command", nargs=argparse.REMAINDER)
    s = sub.add_parser("log")
    s.add_argument("-n", type=int, default=30)
    s = sub.add_parser("build")
    s.add_argument("image", nargs="?", default="netlab-base:trixie")

    args = p.parse_args(argv)
    try:
        return COMMANDS[args.cmd](args)
    except (model.TopologyError, eng.EngineError) as e:
        print(f"netlab: {e}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 130


# --- helpers -----------------------------------------------------------------------------


def _file(args, required: bool) -> Path | None:
    f = getattr(args, "file", None)
    if f:
        return Path(f)
    if Path("netlab.toml").exists():
        return Path("netlab.toml")
    if required:
        raise model.TopologyError("no topology file given, and no ./netlab.toml")
    return None


def _plan(args, quirks: dict | None = None) -> model.Plan:
    path = _file(args, required=True)
    try:
        text = path.read_text()
    except OSError as e:
        raise model.TopologyError(str(e)) from e
    pl = model.plan(model.load(text))
    if pl.ok:
        pl.diagnostics += render.diagnostics(pl, quirks or {})
    return pl


def _engine(args) -> eng.Engine:
    return eng.probe(args.engine, args.verbose)


def _print_diagnostics(pl: model.Plan) -> None:
    for d in pl.diagnostics:
        print(d, file=sys.stderr)


def _lab_name(args, engine: eng.Engine) -> str:
    path = _file(args, required=False)
    if path:
        return model.load(path.read_text()).name
    if args.lab:
        return args.lab
    labs = labmod.observe(engine).labs()
    if len(labs) == 1:
        return labs[0]
    if not labs:
        raise eng.EngineError(f"no netlab lab found on {engine.name}")
    raise eng.EngineError(f"several labs on {engine.name} ({', '.join(labs)}) — pass --lab or a file")


def _table(rows: list[list[str]]) -> str:
    widths = [max(len(r[i]) for r in rows) for i in range(len(rows[0]))]
    return "\n".join("  ".join(c.ljust(w) for c, w in zip(r, widths)).rstrip() for r in rows)


# --- commands ----------------------------------------------------------------------------


def cmd_plan(args) -> int:
    pl = _plan(args)
    _print_diagnostics(pl)
    if not pl.ok:
        return 1
    print(f"lab {pl.lab}\n")
    rows = [["NETWORK", "KIND", "SUBNET", "ENGINE GATEWAY"]]
    rows += [[n.name, n.kind, str(n.subnet), str(render.engine_gateway(n.subnet))] for n in pl.networks]
    print(_table(rows) + "\n")
    rows = [["NODE", "KIND", "IMAGE", "INTERFACES", "ROUTES"]]
    for n in pl.nodes:
        ifaces = [f"eth{i} {x}" for i, x in enumerate(n.interfaces)] or ["-"]
        routes = [str(r) for r in n.routes] or ["-"]
        for i in range(max(len(ifaces), len(routes))):
            rows.append([n.name if i == 0 else "", n.kind if i == 0 else "", n.image if i == 0 else "",
                         ifaces[i] if i < len(ifaces) else "", routes[i] if i < len(routes) else ""])
    print(_table(rows))
    return 0


def cmd_render(args) -> int:
    program = args.engine or os.environ.get("NETLAB_ENGINE")
    if not program:
        try:
            program = _engine(args).name
        except eng.EngineError:
            program = "podman"
    pl = _plan(args, eng.QUIRKS.get(Path(program).name, {}))
    _print_diagnostics(pl)
    if not pl.ok:
        return 1
    print(render.script(render.render(pl), Path(program).name))
    return 0


def cmd_up(args) -> int:
    e = _engine(args)
    pl = _plan(args, eng.QUIRKS.get(e.name, {}))
    _print_diagnostics(pl)
    if not pl.ok:
        return 1
    steps = render.render(pl)
    if args.dry_run:
        print(render.script(steps, e.name))
        return 0
    labmod.ensure_images(e, pl)
    labmod.apply(e, pl, steps)
    d = labmod.drift(pl, labmod.observe(e, pl.lab))
    if d:
        # Existing containers were adopted as they are, not repaired (REBUILD.md OQ-1).
        print(f"\nlab {pl.lab} is up on {e.name}, but differs from the plan:", file=sys.stderr)
        for x in d:
            print(f"  {x.node}: {x.message}", file=sys.stderr)
        print("Change it back by hand, or `netlab down` and `up` again to rebuild it.", file=sys.stderr)
        return 0
    print(f"\nlab {pl.lab} is up on {e.name}. Try: netlab exec {pl.nodes[0].name}", file=sys.stderr)
    return 0


def cmd_status(args) -> int:
    e = _engine(args)
    name = _lab_name(args, e)
    seen = labmod.observe(e, name)
    print(f"lab {name} on {e.name}\n")
    if not seen.containers and not seen.networks:
        print("nothing running")
    if seen.containers:
        rows = [["NODE", "CONTAINER", "STATUS", "IMAGE", "ADDRESSES"]]
        for c in sorted(seen.containers, key=lambda c: c.node):
            status = c.status if c.status == "running" else f"{c.status} ({c.exit_code})"
            addrs = " ".join(f"{a}@{n}" for n, a in sorted(c.networks.items())) or "-"
            rows.append([c.node, c.name, status, c.image, addrs])
        print(_table(rows) + "\n")
    if seen.networks:
        rows = [["NETWORK", "LINK", "SUBNET"]]
        rows += [[n.name, n.link, n.subnet] for n in sorted(seen.networks, key=lambda n: n.name)]
        print(_table(rows))

    path = _file(args, required=False)
    if path:
        pl = _plan(args)
        if pl.ok:
            d = labmod.drift(pl, seen)
            print()
            if d:
                print("differs from the plan:")
                for x in d:
                    print(f"  {x.node}: {x.message}")
            else:
                print("matches the plan")
    return 0


def cmd_inspect(args) -> int:
    e = _engine(args)
    c = labmod.resolve(e, args.node, args.lab)
    # The engine's own JSON, not ours: reformatting it would be deciding what matters.
    print(json.dumps(c.raw, indent=2))
    return 0


def cmd_exec(args) -> int:
    e = _engine(args)
    c = labmod.resolve(e, args.node, args.lab)
    command = args.command or ["bash"]
    flags = ["-it"] if sys.stdin.isatty() else ["-i"]
    argv = [e.program, "exec", *flags, c.name, *command]
    print("$ " + shlex.join([e.name, "exec", *flags, c.name, *command]), file=sys.stderr)
    os.execv(e.program, argv)


def cmd_down(args) -> int:
    e = _engine(args)
    name = _lab_name(args, e)
    seen = labmod.observe(e, name)
    if not seen.containers and not seen.networks:
        print(f"nothing labelled {render.LABEL_LAB}={name} on {e.name}", file=sys.stderr)
        return 0
    print(f"This removes everything labelled {render.LABEL_LAB}={name} on {e.name}:", file=sys.stderr)
    for c in seen.containers:
        print(f"  container {c.name} ({c.status})", file=sys.stderr)
    for n in seen.networks:
        print(f"  network   {n.name}", file=sys.stderr)
    if not args.yes:
        if not sys.stdin.isatty():
            print("netlab: not a terminal — pass --yes to confirm", file=sys.stderr)
            return 1
        if input("Remove them? [y/N] ").strip().lower() not in ("y", "yes"):
            return 1
    labmod.remove(e, seen)
    return 0


def cmd_log(args) -> int:
    path = eng.log_path()
    if not path.exists():
        print(f"no commands logged yet ({path})", file=sys.stderr)
        return 0
    lines = path.read_text().splitlines()[-args.n:]
    for line in lines:
        r = json.loads(line)
        status = "timeout" if r["exit"] is None else f"exit {r['exit']}"
        print(f"{r['time']}  {status:<8} {r['seconds']:>6.2f}s  {r['command']}")
    print(f"\n({path})", file=sys.stderr)
    return 0


def cmd_build(args) -> int:
    if args.image not in labmod.BUILDABLE:
        raise eng.EngineError(f"{args.image} is not one of this project's images ({', '.join(labmod.BUILDABLE)})")
    labmod.build(_engine(args), args.image)
    return 0


COMMANDS = {
    "plan": cmd_plan, "render": cmd_render, "up": cmd_up, "status": cmd_status,
    "inspect": cmd_inspect, "exec": cmd_exec, "down": cmd_down, "log": cmd_log, "build": cmd_build,
}

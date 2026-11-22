"""The pure half: model, plan, render, drift. No engine needed — run with
`python3 -m unittest discover -s tests` from prototype/."""

import unittest
from ipaddress import IPv4Address, IPv4Network
from pathlib import Path

from netlab import lab, model, render

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def plan_of(text: str) -> model.Plan:
    pl = model.plan(model.load(text))
    if pl.ok:
        pl.diagnostics += render.diagnostics(pl, {})
    return pl


def errors(pl: model.Plan) -> list[str]:
    return [d.message for d in pl.diagnostics if d.level == "error"]


DEMO = (EXAMPLES / "demo.toml").read_text()


class Allocation(unittest.TestCase):
    def test_routers_get_the_low_addresses(self):
        pl = plan_of(DEMO)
        self.assertTrue(pl.ok, pl.diagnostics)
        self.assertEqual(pl.node("r1").interfaces[0].address, IPv4Address("10.0.1.1"))
        self.assertEqual(pl.node("pc1").interfaces[0].address, IPv4Address("10.0.1.2"))

    def test_hosts_default_to_the_router_on_their_link(self):
        pl = plan_of(DEMO)
        self.assertEqual([str(r) for r in pl.node("pc2").routes], ["default via 10.0.2.1"])
        self.assertEqual(pl.node("r1").routes, [])
        self.assertTrue(pl.node("r1").forwarding)
        self.assertFalse(pl.node("pc1").forwarding)

    def test_explicit_addresses_are_skipped_by_allocation(self):
        pl = plan_of('name="t"\n[nodes]\na={kind="host"}\nb={kind="host"}\n'
                     '[[links]]\nsubnet="10.0.0.0/24"\nmembers={a="10.0.0.1",b="auto"}\n')
        self.assertEqual(pl.node("b").interfaces[0].address, IPv4Address("10.0.0.2"))

    def test_every_example_plans_cleanly(self):
        for path in EXAMPLES.glob("*.toml"):
            with self.subTest(path.name):
                self.assertEqual(errors(plan_of(path.read_text())), [])


class Validation(unittest.TestCase):
    def test_overlap_unknown_node_and_broadcast(self):
        pl = plan_of('name="t"\n[nodes]\na={}\nb={}\n'
                     '[[links]]\nsubnet="10.9.0.0/29"\nmembers=["a","b"]\n'
                     '[[links]]\nsubnet="10.9.0.0/24"\nmembers={a="10.9.0.255",c="auto"}\n')
        msgs = " | ".join(errors(pl))
        self.assertIn("no node called c", msgs)
        self.assertIn("broadcast", msgs)
        self.assertIn("overlaps", msgs)

    def test_a_cable_has_two_ends(self):
        pl = plan_of('name="t"\n[nodes]\na={}\nb={}\nc={}\n'
                     '[[links]]\nkind="cable"\nsubnet="10.0.0.0/24"\nmembers=["a","b","c"]\n')
        self.assertIn("exactly two", " ".join(errors(pl)))

    def test_route_via_must_be_on_a_link(self):
        pl = plan_of('name="t"\n[nodes]\na={routes=["10.5.0.0/16 via 10.1.1.1"]}\nb={}\n'
                     '[[links]]\nsubnet="10.0.0.0/24"\nmembers=["a","b"]\n')
        self.assertIn("not on any of its links", " ".join(errors(pl)))

    def test_bad_toml_is_a_topology_error(self):
        with self.assertRaises(model.TopologyError):
            model.load("name = ")


class EngineConstraints(unittest.TestCase):
    """The core allows these; engine networks do not, so render.py says so."""

    def test_a_slash_30_has_no_room_for_the_engine_gateway(self):
        pl = plan_of('name="t"\n[nodes]\na={}\nb={}\n[[links]]\nsubnet="10.0.0.0/31"\nmembers=["a","b"]\n')
        self.assertIn("too small", " ".join(errors(pl)))

    def test_the_gateway_address_is_taken(self):
        pl = plan_of('name="t"\n[nodes]\na={}\nb={}\n'
                     '[[links]]\nsubnet="10.0.0.0/24"\nmembers={a="10.0.0.254",b="auto"}\n')
        self.assertIn("engine's gateway", " ".join(errors(pl)))

    def test_core_alone_accepts_a_slash_31(self):
        pl = model.plan(model.load('name="t"\n[nodes]\na={}\nb={}\n[[links]]\nsubnet="10.0.0.0/31"\nmembers=["a","b"]\n'))
        self.assertTrue(pl.ok, pl.diagnostics)


class Render(unittest.TestCase):
    def test_everything_carries_the_lab_label(self):
        steps = render.render(plan_of(DEMO))
        for s in steps:
            if s.creates:
                self.assertIn(f"{render.LABEL_LAB}=demo", s.args, s.args)

    def test_second_interfaces_are_connected_before_start(self):
        args = [s.args for s in render.render(plan_of(DEMO)) if s.container == "demo-r1" or s.creates == ("container", "demo-r1")]
        verbs = [a[0] if a[0] != "network" else "connect" for a in args]
        self.assertEqual(verbs[:3], ["create", "connect", "start"])

    def test_the_script_is_the_same_steps(self):
        steps = render.render(plan_of(DEMO))
        text = render.script(steps, "podman")
        self.assertEqual(text.count("\npodman "), len(steps))


class Drift(unittest.TestCase):
    def container(self, name, node, nets, status="running"):
        return lab.Container(name, "id", node, "demo", status, 0, "netlab-base:trixie", nets, {})

    def test_matching_lab_has_no_drift(self):
        pl = plan_of(DEMO)
        seen = lab.Observed([
            self.container("demo-pc1", "pc1", {"demo-pc1-r1": "10.0.1.2"}),
            self.container("demo-r1", "r1", {"demo-pc1-r1": "10.0.1.1", "demo-r1-pc2": "10.0.2.1"}),
            self.container("demo-pc2", "pc2", {"demo-r1-pc2": "10.0.2.2"}),
        ], [])
        self.assertEqual(lab.drift(pl, seen), [])

    def test_hand_made_changes_are_reported(self):
        pl = plan_of(DEMO)
        seen = lab.Observed([
            self.container("demo-pc1", "pc1", {"demo-pc1-r1": "10.0.1.9"}),
            self.container("demo-r1", "r1", {"demo-pc1-r1": "10.0.1.1"}, status="exited"),
            self.container("demo-extra", "extra", {}),
        ], [])
        msgs = [f"{d.node}: {d.message}" for d in lab.drift(pl, seen)]
        self.assertIn("pc1: demo-pc1-r1: address is 10.0.1.9, plan says 10.0.1.2", msgs)
        self.assertIn("r1: not attached to demo-r1-pc2", msgs)
        self.assertIn("pc2: planned, but no container", msgs)
        self.assertTrue(any("exited" in m for m in msgs))
        self.assertTrue(any("not in the plan" in m for m in msgs))


if __name__ == "__main__":
    unittest.main()

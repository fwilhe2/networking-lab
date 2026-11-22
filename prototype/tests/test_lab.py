"""Against a real engine: up, ping across the router, isolation, down. Skipped unless
NETLAB_INTEGRATION names an engine:

    NETLAB_INTEGRATION=podman python3 -m unittest tests.test_lab
    NETLAB_INTEGRATION=docker python3 -m unittest tests.test_lab

Uses a lab called `itest`, so it does not touch a running `demo`.
"""

import os
import subprocess
import sys
import unittest
from pathlib import Path

ENGINE = os.environ.get("NETLAB_INTEGRATION")
ROOT = Path(__file__).resolve().parent.parent
TOPOLOGY = (ROOT / "examples" / "demo.toml").read_text().replace('name = "demo"', 'name = "itest"')


def netlab(*args, check=True):
    return subprocess.run(
        [sys.executable, "-m", "netlab", "--engine", ENGINE, *args],
        cwd=ROOT, text=True, capture_output=True, check=check,
    )


@unittest.skipUnless(ENGINE, "set NETLAB_INTEGRATION=podman|docker to run against a real engine")
class Lifecycle(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.file = ROOT / "tests" / "itest.toml"
        cls.file.write_text(TOPOLOGY)
        netlab("up", str(cls.file))

    @classmethod
    def tearDownClass(cls):
        netlab("down", "-y", str(cls.file), check=False)
        cls.file.unlink()

    def test_status_matches_the_plan(self):
        self.assertIn("matches the plan", netlab("status", str(self.file)).stdout)

    def test_pc1_reaches_pc2_through_r1(self):
        out = netlab("--lab", "itest", "exec", "pc1", "ping", "-c1", "-W2", "10.0.2.2").stdout
        self.assertIn("ttl=63", out)  # one hop: it went through the router

    def test_the_lab_is_isolated(self):
        r = netlab("--lab", "itest", "exec", "pc1", "ping", "-c1", "-W1", "1.1.1.1", check=False)
        self.assertNotEqual(r.returncode, 0)


if __name__ == "__main__":
    unittest.main()

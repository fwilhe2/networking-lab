"""Finding a container engine and running it — every call visible, every call logged.

The agnostic layer is the docker CLI dialect that podman, docker and nerdctl share
(REBUILD.md §5.1), not compose. That also means rootless podman needs **no socket**: the
socket was only ever needed because `podman compose` delegates to docker-compose.

Every call is printed (mutations always, reads with -v) and appended to a JSON-lines command
log, so you can see exactly what the app did and replay it by hand.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

CANDIDATES = ("podman", "docker", "nerdctl")

# Where engines differ inside the shared dialect. Keep every difference here, with a reason,
# so the rest of the code can pretend there is one dialect.
QUIRKS: dict[str, dict[str, object]] = {
    "podman": {},
    "docker": {},
    "nerdctl": {
        # Untested. nerdctl has (had?) no `network connect`, so a node on more than one
        # network cannot be built the way render.py builds it. (verify)
        "network_connect": False,
    },
}

TIMEOUT_QUICK = 30
TIMEOUT_SLOW = 900  # image builds and pulls


class EngineError(Exception):
    pass


def log_path() -> Path:
    base = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    return Path(base) / "netlab" / "commands.jsonl"


def _dim(s: str) -> str:
    return f"\033[2m{s}\033[0m" if sys.stderr.isatty() else s


@dataclass
class Engine:
    program: str  # what we run: "podman" or an absolute path
    verbose: bool = False

    @property
    def name(self) -> str:
        return Path(self.program).name

    def quirk(self, key: str, default: object = True) -> object:
        return QUIRKS.get(self.name, {}).get(key, default)

    def run(
        self,
        args: list[str],
        *,
        mutates: bool = True,
        check: bool = True,
        timeout: int = TIMEOUT_QUICK,
        stream: bool = False,
    ) -> subprocess.CompletedProcess:
        argv = [self.program, *args]
        shown = shlex.join([self.name, *args])
        if mutates or self.verbose:
            print(("$ " + shown) if mutates else _dim("$ " + shown), file=sys.stderr)

        start = time.monotonic()
        try:
            proc = subprocess.run(
                argv,
                stdout=None if stream else subprocess.PIPE,
                stderr=None if stream else subprocess.PIPE,
                text=True,
                timeout=timeout,
            )
        except subprocess.TimeoutExpired:
            self._log(shown, None, time.monotonic() - start, "timed out")
            raise EngineError(f"`{shown}` did not finish within {timeout}s") from None
        except FileNotFoundError:
            raise EngineError(f"{self.program} is not installed") from None

        self._log(shown, proc.returncode, time.monotonic() - start, proc.stderr or "")
        if check and proc.returncode != 0:
            detail = (proc.stderr or "").strip() or f"exit status {proc.returncode}"
            raise EngineError(f"`{shown}` failed: {detail}")
        return proc

    def read(self, args: list[str], **kw) -> subprocess.CompletedProcess:
        """A call that changes nothing — printed only with -v, but always logged."""
        return self.run(args, mutates=False, **kw)

    def exists(self, kind: str, name: str) -> bool:
        # `inspect` exit status is the one existence test all three engines share
        # (podman has `container exists`, docker does not).
        sub = {"container": ["container", "inspect"], "network": ["network", "inspect"], "image": ["image", "inspect"]}[kind]
        return self.read([*sub, name], check=False).returncode == 0

    def _log(self, shown: str, rc: int | None, seconds: float, stderr: str) -> None:
        path = log_path()
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("a") as f:
                f.write(json.dumps({
                    "time": time.strftime("%Y-%m-%dT%H:%M:%S"),
                    "command": shown,
                    "exit": rc,
                    "seconds": round(seconds, 3),
                    "stderr": stderr[-2000:],
                }) + "\n")
        except OSError:
            pass  # a log we cannot write must never stop the lab


def probe(preferred: str | None = None, verbose: bool = False) -> Engine:
    """The first engine that is installed *and* answers. Says why when none does."""
    wanted = preferred or os.environ.get("NETLAB_ENGINE")
    candidates = [wanted] if wanted else list(CANDIDATES)
    problems = []
    for c in candidates:
        program = shutil.which(c)
        if program is None:
            problems.append(f"{c}: not installed")
            continue
        engine = Engine(program, verbose)
        try:
            proc = engine.read(["info"], check=False)
        except EngineError as e:
            problems.append(f"{c}: {e}")
            continue
        if proc.returncode == 0:
            return engine
        problems.append(f"{c}: installed but not answering — {_hint(engine.name)}\n    {proc.stderr.strip().splitlines()[-1] if proc.stderr.strip() else ''}")
    raise EngineError("no usable container engine:\n  " + "\n  ".join(problems))


def _hint(name: str) -> str:
    if name == "docker":
        return "is the daemon running, and may you use its socket (docker group, or rootless docker)?"
    if name == "podman":
        return "on macOS, `podman machine start`"
    return "check `" + name + " info`"

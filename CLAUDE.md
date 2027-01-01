# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A lab for computer networks: a topology in TOML becomes containers on podman or docker. Rust, one
shared core with native shells after the `fwilhe2/editor` template: the command line, and GNOME.

## Commands

```sh
scripts/install-deps.sh                               # everything needed, on Debian and Fedora
scripts/check.sh                                      # what CI runs without an engine
cargo test -p networking-lab-core edit                # one crate, one module
cargo deny --locked check advisories bans sources     # and `reuse lint`: CI runs both
cargo run -- plan examples/demo.toml
scripts/run.sh                                        # the window, on a sample that uses everything
scripts/try-packages.sh DIR                           # packages from scripts/package.sh, on clean systems
NETWORKING_LAB_TEST_ENGINE=podman cargo test --test engine
```

Without `NETWORKING_LAB_TEST_ENGINE` the tests in `cli/tests/engine.rs` pass without doing anything. With
podman, add `-- --test-threads=2`: podman serialises its work, and four labs at once are slower.

## Architecture

```
core/     topology, planning, edits, undo, FRR config, reading packets    no I/O, knows no engine
engine/   plan → commands (render.rs, pure), running them, observing   no UI
cli/      a shell
ui_gtk/   a shell, for GNOME; doc/shells/gtk.md says how it should feel
```

- **`core` does no I/O and names no engine.** What an engine cannot do is a diagnostic from
  `engine/src/render.rs`, never a rule in `core/src/plan.rs`.
- **A shell holds no state and no rule.** It has an `App` (the document) and a `Lab` (what runs). If a
  shell needs to decide something, the decision belongs below it.
- **Every `pub fn` on `App` and `Lab` needs a row in `doc/cli-parity.md`**, and every `Command` a
  subcommand and a line in `examples/sample.sh`. Tests enforce it.
- **Observers are called with no lock held**, because they read straight back.
- **State is asked of the engine by label, never remembered.** That is how a lab started by an earlier
  run or by the rendered script is recognised.
- **Never change or remove what the user did not ask about.** `up` leaves running nodes alone, except
  for the lab's own lines in their `/etc/hosts`. Drift is reported, and only labelled objects are ever
  removed.
- **IPv4 and IPv6 are equal.** Loop over `Family::ALL`. A feature that works for one is half done.
- **Images are Debian stable, never Alpine**, and are data: nothing else in the code names one.
- **`ui_gtk` is not a default member**, because it needs GTK and VTE to build. Name it: `-p networking-lab-gtk`.
  Only `window.rs`, `inspector.rs`, `drawer.rs`, `layers.rs` and the bars need a display; keep it so.

- **No new terms without asking.** Before adding a crate, a tool, an action or an image, read its licence.
  Anything beyond an ordinary open-source licence is the user's decision. Actions are named by commit, and
  every file carries SPDX lines (`doc/third-party.md`).

- **A switch joins links into one LAN per VLAN** (`core/src/lan.rs`). Ask a `PlanInterface` for its `lan`, not
  its `link`, to know who hears whom. A subnet is written once per VLAN.
- **Nothing from other makers.** Symbols, texts and exercises are drawn and written here, from public standards.
  No exam questions, and no names of vendors or of their exams.

## Things that cost time

- The top of `engine/src/render.rs` lists how the engines differ. All of it was checked on real ones; add
  to it only what you have checked.
- Unit tests use `engine/tests/stub-engine`, a symlinked script. Do not write executables in tests:
  another thread's fork can hold them open, and running them fails with "text file busy".
- Podman refuses a subnet that docker has in use, so tests move the subnets for docker, and each lab in
  `cli/tests/engine.rs` has its own.
- Podman adds IPv4 to a network created with only IPv6. Docker disables IPv6 on one with only IPv4.
- `core/tests/third_party.rs` rewrites `core/src/third_party/data.rs` and fails when a dependency changed.
  Read the diff and commit it.
- An engine call can hang, and a child it leaves behind can hold the pipes open. `Engine::call` copes with
  both; go through it.
- Podman needs the real session bus. A window tested under `dbus-run-session` cannot start a lab.
- A process that follows the engine outlives a window that does not stop it.
- tcpdump refuses an interface that is down, and ends when it goes down. `engine/src/capture.rs` restarts it.
- The engine's bridge is a party on every link, with a MAC address of its own. It asks for addresses too.
- That bridge has the top address of the subnet on podman, unless the plan needs it (`gateway_in_the_way`).
- That bridge also eats frames to 01:80:c2:00:00:02 and :0e: no LACP, and LLDP only with another agent type.
- Docker insists on a subnet, so a cable to a switch gets a placeholder, which is flushed.
- Linux answers ARP for any address it has, on any interface. Two routers that share one need a rule.
- A container inherits network settings from its host, and may only read them. Fedora and Ubuntu differ, so
  what a program needs is set with `--sysctl` when the node is made.
- FRR's daemons exit without `SYS_ADMIN`.
- Ubuntu's AppArmor profiles go by a program's path, and hold in podman's containers too: tcpdump, vrrpd, ospfd.
  What fails only in CI may be one of them. `sudo dmesg | grep DENIED` on the runner tells.
- `nft` syntax and the like are only checked by the real-engine tests. Run them after changing `render.rs`.

## Working here

Write the failing test first. Keep commits small, push each one, and keep CI green.

**Issues are files in `issues/`**, not on GitHub: one each, with *Problem*, *Proposal*, *To do* and *Caveats*.
Read them before starting work. The commit that does the work ticks its boxes, and the one that finishes an
issue deletes the file. Before calling work done, say which boxes are still open. `/new-issue` writes one,
`/tidy-issues` holds them against the code, and `/suggest-task` picks what to do next.

---
name: audit-code
description: Audit existing code against the repository's design rules, above all that the command line and the GNOME window hold no rule, that core does no I/O and names no engine, and that every decision lives in one place; then IPv4 and IPv6 alike, simplicity, least surprise and Rust idioms. Takes a crate, path, feature or commit range, or the whole tree; reports verified, ranked findings and changes nothing unless asked to fix. Use when the user asks for a code audit, an architecture or design review, a check for logic in the UI, or whether code is simple, idiomatic or in the right place. Not for hunting bugs in a diff (code-review) or for issue files (tidy-issues).
---

# Audit the code

One question comes first: **is this decided in the right place?** After that: is it simple, does it do what its name
says, and is it written the way the rest of the tree is?

An audit reports. Change code only when the user asked for fixes (step 6). Work alone: spawn no agents unless the user
asks for them.

## 0. Scope and rules

The argument is a crate, a path, a feature or a commit range. Without one, audit the whole tree: run every search
below, read in depth where they point, and say in the report what was not read.

Read first, because they decide what counts as a finding: `CLAUDE.md`, `doc/design.md` (sections 3, 4 and 10),
`doc/shells/gtk.md` ("Where things are decided" and "Gaps"), `ls issues/`, and `git status -sb`. Uncommitted work is
somebody's, so audit around it.

## 1. Which layer decides

| Layer | Its own | Never |
|---|---|---|
| `core` | what a topology means, addresses, LANs, routes, configuration files, edits and undo, reading packets, where nodes are drawn | I/O, an engine's name, a toolkit |
| `engine` | what an engine can do and how it is told, running and observing | a word about how something looks |
| `cli`, `ui_gtk` | parsing arguments, printing, drawing, widgets, turning an event into a `Command` | a rule, or state beside `App` and `Lab` |

Ask of each branch, constant and computation in a shell:

1. Would the other shell have to give the same answer? Then it belongs below.
2. Could a test check it with no window and no terminal? Then it can live below, even if only one shell has it today.
3. Does it exist only because of this toolkit or this screen? Then it is the shell's.

Each hit here is a place to read, not a finding:

```sh
# I/O or an engine in core. Tests and comments are fine.
grep -rnE 'std::(fs|net|process|env)|podman|docker' core/src --include=*.rs

# A shell that takes the topology or the plan apart.
grep -rnE 'Kind::|Family::|\.links|\.members|\.subnet|\.interfaces' cli/src ui_gtk/src --include=*.rs

# Several edits for one gesture: is it one undo step?
grep -rnE '\.apply(_all)?\(' cli/src ui_gtk/src --include=*.rs

# A shell that talks to an engine past Lab, or a call past Engine::call.
grep -rn 'Command::new' cli/src ui_gtk/src engine/src --include=*.rs

# One version of IP without the other, and images named outside the data.
grep -rnE 'V4|V6|Ipv4|Ipv6' core/src engine/src --include=*.rs | grep -v 'Family::ALL'
grep -rnE 'trixie|ghcr\.io|debian' core/src engine/src cli/src ui_gtk/src --include=*.rs
```

Not findings: a `match` over `Kind` that picks a colour, symbol or key, a gap the docs list, and whatever a comment gives
a good reason for. Challenge the reason only with evidence that it no longer holds.

## 2. This repository's promises

- Observers are called with no lock held.
- What runs is asked of the engine by label, never remembered.
- Nothing the user did not ask about is changed or removed, and only labelled objects ever are.
- Who hears whom is asked of a `PlanInterface`'s `lan`, not its `link`.
- What an engine cannot do is a diagnostic in `engine/src/render.rs`, not a rule in `core/src/plan.rs`.
- What the window can do, the command line can do through the same method (`doc/cli-parity.md`).
- The picture never lies: the window shows what was measured, and not what was hoped for.

## 3. Simplicity and least surprise

- **One concept, one place, one job.** Two ways to do one thing, an option nobody needs, a layer that only passes calls
  on, a trait with one implementation.
- **A name says what happens.** A getter that changes something, a `bool` nobody can read at the call, an error that is
  swallowed where the caller had to know.
- **The same thing is done the same way.** Look at the neighbours before calling a shape wrong.
- **Deciding and drawing in one function** cannot be tested. Apart, they can.

## 4. Rust idioms

Clippy sees much of this, so look for what it cannot:

- States that cannot happen but can be written: `bool`s that exclude each other, a `String` where an enum would do.
- A wildcard `_` over our own enum, where a new variant should fail to compile.
- `unwrap` and `expect` on what a file, a user, an engine or a captured packet supplies.
- A lock held across a callback, and cloning only to quiet the borrow checker.
- `pub` without a caller outside, and comments that repeat the code.

## 5. Verify, rank, report

Before a finding goes in, open every place it names, read the callers, and try to refute it. Is it deliberate? Does an
issue own it already? Does the layer below have the answer, and does it agree in every case? Would the fix leave less
to know than before? If not, drop it.

Rank by what it costs:

1. **Wrong today:** the shells disagree, one version of IP is left out, or a promise is broken. Give the input.
2. **A decision in the wrong layer.**
3. **A surprise** that will mislead the next person.
4. **Complexity** that can be deleted, then **idiom**.

Report a sentence or two first: how well the boundaries hold, and the finding that matters most. Then a numbered list,
each with `file:line`, the rule it breaks, the fix, and its size. Then what came out clean and what was not read. One
cause is one finding. Leave out taste. Finding nothing is a result, so say so.

Then offer to fix the small ones, and to file the large ones with `/new-issue`.

## 6. Fixing, when asked

- One finding per commit, the failing test first, and the behaviour unchanged unless it was wrong.
- The lower layer first, then both shells in the same piece of work, and their copies deleted.
- A change to the drawing is proved with `--render-to` from before and after.
- `scripts/check.sh` for everything, and the tests on real engines after changing `engine`.
- Commit and push as `CLAUDE.md` says.

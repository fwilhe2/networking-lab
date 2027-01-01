<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: CC-BY-4.0
-->

# What others made

Nearly every licence asks that its text goes along with each copy. This is how that is done, and how
nothing arrives unseen. It follows `fwilhe2/grind`.

The list, its test and the About page are adapted from there, where they are AGPL-3.0-or-later. Florian
Wilhelm holds the copyright and grants them here under GPL-3.0-or-later.

## What is ours

| What | Licence | Why |
|---|---|---|
| Code, with its scripts, tests and workflows | GPL-3.0-or-later | |
| `examples/` | MIT | People start their own labs from these, and owe only a credit |
| `doc/`, `issues/`, `README.md`, `CLAUDE.md`, `.claude/skills/` | CC-BY-4.0 | Texts and pictures are quoted and translated, which a licence for programs does not fit |
| The window's AppStream metadata | CC0-1.0 | The format asks for a permissive one |

Each file says which, or `REUSE.toml` does for it. `OURS_OTHERWISE` in `core/tests/third_party.rs` holds them
to this table.

## The list

`networking_lab_core::third_party` has every crate that ends up in a program, and Rust's standard
library, each with its own licence files. `networking-lab licences` prints them, and the window has
them under About ▸ Legal.

Nobody writes it by hand. `core/tests/third_party.rs` makes it from `cargo metadata`, for all
programs and all platforms at once, and leaves out what only builds or tests need. When the list is
out of date the test fails **and writes the new one**. So after a dependency has changed: run
`cargo test`, read the diff of `core/src/third_party/data.rs`, commit it.

## What stops a change

| What | Where |
|---|---|
| A crate under a licence nobody has looked at | `ALLOWED` in `core/tests/third_party.rs` |
| A list that is out of date | the same test |
| A file that does not say what it is under | `reuse lint`, in CI |
| A font, icon or text of someone else that is not on the list | `EXTRAS` in the same test |
| A known vulnerability, or a crate that is no longer maintained | `cargo deny`, on every push and each Monday |
| A crate from somewhere other than crates.io | the same |

Licences go on `ALLOWED` once someone has checked that they may be combined with
GPL-3.0-or-later. An advisory that has to stay goes into `deny.toml` with the reason.

GitHub's actions are named by commit, because a tag can be moved. Dependabot moves them, the crates
and the Rust version in `rust-toolchain.toml`, once a week. New crates need a new list too: a
workflow commits it, with the `PUSH_TOKEN` among Dependabot's secrets. That is a fine-grained token
for this repository only, with `Contents: read and write`. When it has expired, run
`scripts/third-party.sh` and make a new one.

## What is not on the list

- **GTK, libadwaita, VTE and glibc.** The system brings them, with their notices. The crates that
  call them are on the list.
- **The images nodes run on.** They are Debian with packages of Debian, and each package keeps its
  terms in `/usr/share/doc/PACKAGE/copyright`. They follow a tag and not a digest on purpose: they
  are built anew every week to get Debian's security updates.
- **podman and docker.** They are used, not shipped.

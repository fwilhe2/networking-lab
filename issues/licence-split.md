<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# A lab started from an example owes only a credit

## Problem

Everything is GPL-3.0-or-later, the examples included. People copy those to start their own lab, which then
falls under the GPL when it is passed on.

## Proposal

Decided on 2027-01-01, as in `fwilhe2/grind`: code stays GPL-3.0-or-later, prose becomes CC-BY-4.0, and
`examples/` becomes MIT.

## To do

- [ ] `LICENSES/CC-BY-4.0.txt`. MIT's text is there already.
- [ ] `examples/` under MIT: `REUSE.toml` for the `.toml` files, the header of `sample.sh`.
- [ ] Prose under CC-BY-4.0: `doc/`, `issues/`, `README.md`, `CLAUDE.md`, `.claude/skills/` and the pictures. The
      template in `.claude/skills/new-issue/SKILL.md` too.
- [ ] `core/tests/third_party.rs` only accepts GPL-3.0-or-later as ours. It has to know the other two.
- [ ] The README's "License", and `doc/third-party.md`.
- [ ] `reuse lint` and the tests pass.

## Caveats

- Some examples are compiled into tests with `include_str!`. MIT may be combined with the GPL, so that is fine.

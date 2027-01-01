<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: CC-BY-4.0
-->

# There are networks to explore that look like real ones

## Problem

Every file in `examples/` shows one idea with a handful of nodes. Nothing shows how the ideas work together,
which is what somebody meets in a real network. This comes first of what is planned
(`doc/design.md`, section 8): it needs nothing new and teaches the most.

## Proposal

Four networks in `examples/`. Each says in its first lines what it shows and what to break, as the others do.

- **A small company**: an office, a server network, a DMZ and one way out.
- **Two sites** joined over a provider.
- **A data centre** with leaves and spines.
- **A home** behind a provider's router.

## To do

- [x] The small company: `company.toml`, with its test, its drawing, exercise 17 and a line in the README.
- [x] Two sites over a provider: `two-sites.toml`, with its test, its drawing, exercise 18 and a line in the README.
- [ ] The data centre. Decide the routing first: OSPF is there, BGP is not.
- [ ] The home. `internet.toml` is close already: decide whether to extend it or to add a file.
- [ ] Each one comes up and checks out on podman and docker, with a test in `cli/tests/engine.rs` and a subnet
      of its own.
- [ ] `core/src/layout.rs` draws each so that it can be read, without a `[layout]` in the file.
- [ ] An exercise for each in `doc/exercises.md`, and a line in the README.

## Caveats

- Each real lab makes CI slower. Measure it, and decide whether all of them run on every push.
- A proxy in the company or the data centre waits for [haproxy.md](haproxy.md). They are worth having without.

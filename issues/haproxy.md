<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# A lab can have a load balancer

## Problem

The kinds of node are host, router, server and switch (`Kind` in `core/src/topology.rs`). There is no way to
show one address with several servers behind it, short of an image of your own.

## Proposal

A fifth kind that runs HAProxy from Debian's package. Decided on 2027-01-01: HAProxy and not Envoy, because
Envoy is not in Debian. As with a server and its Caddyfile (`core/src/caddy.rs`), the configuration is made
from the topology, and a file in the topology replaces it.

## To do

- [ ] Decide the name of the kind, and how the topology says which servers are behind it.
- [ ] The configuration, made in `core`, for IPv4 and IPv6 alike.
- [ ] An image in `engine/images/`, known to `engine/src/lab.rs` and published by `.github/workflows/images.yml`.
- [ ] The command line: `add --kind`, and a line in `examples/sample.sh`.
- [ ] The window: a symbol drawn here, a key, and the inspector.
- [ ] An example to stop one of the servers in, tested on both engines.

## Caveats

- LDAP was planned as the kind after this one (`doc/design.md`, section 8). It is not part of this.
- A check that a service answers, and not only its node, would help here and for servers. It is not part of this
  either.

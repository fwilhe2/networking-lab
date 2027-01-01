<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# The exam practice has port security, DHCP snooping and a DHCP relay

## Problem

`doc/ccna-practice.md` lists all three under "What there is not", although Debian has what they need.

## Proposal

Decided on 2027-01-01: add what Debian can do. Each gets a way to say it in the topology, an example or an
addition to one, and an exercise written here.

## To do

- [ ] Find out what does each job, in a real lab on both engines. To try first: `dhcp-relay` of dnsmasq for the
      relay, and nftables' `bridge` family or the bridge's own port settings for the other two.
- [ ] Decide for each whether it is a setting in the topology, or `run` and `files` in an example are enough.
- [ ] DHCP relay, for IPv4 and IPv6. It then leaves the gaps in `doc/design.md`, section 10.
- [ ] DHCP snooping on a switch.
- [ ] Port security on a switch.
- [ ] The guide: the three move from "What there is not" to "What there is", each with an exercise.

## Caveats

- Out of scope, and staying in the guide's list: rapid spanning tree (`mstpd` is not in Debian) and LACP (needs
  cables without the engine's bridge).
- ARP inspection is in the same line of the guide, but nothing was decided about it.
- No exam questions (`CLAUDE.md`).

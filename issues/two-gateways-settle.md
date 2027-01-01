<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# The two routers of two-gateways always settle who leads

## Problem

`a_second_gateway_takes_over` in `cli/tests/engine.rs` fails now and then in CI, on podman. Two of its failures on
2027-01-01:

- After 60 seconds IPv4 still went through r2, although r1 has the higher priority (run 53123103863).
- On r1, vrrpd ran but took no part: `Initialize` for both IP versions (run 53125136636). Then nobody leads, both
  have the shared address, and packets go wherever they happen to.

Both routers leading for IPv6 was found on the way and is mended in `examples/two-gateways.toml`. It was another
cause: the kernel took the shared address for a duplicate.

## Proposal

Find out on GitHub's runners, where it happens. The test now says what each node knew, with vrrpd's own log.

## To do

- [ ] Read from a failure why vrrpd does not start the group.
- [ ] Mend it in the example.
- [ ] The lab tests pass on many runners in a row.

## Caveats

- Not reproduced here in some 50 starts on podman, with and without load.
- Ruled out: an ICMP redirect that pc remembers, and a zebra that stands still while the script runs. vrrpd recovers
  from that by itself.
- Waiting longer would only hide it.

<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Open questions

What only the maintainer can decide or do. Each says what holds until then. An answered one leaves this
file: its answer goes where it belongs. Older questions are in [design.md](design.md), section 9.

## To do by hand

1. **A `PUSH_TOKEN` for Dependabot?** Its pull requests need a new third-party list. The workflow that
   commits it needs a fine-grained token for this repository, `Contents: read and write` only, stored as a
   *Dependabot* secret. *Until then:* those pull requests stay red until `scripts/third-party.sh` has run.
2. **How does the window feel on a real GNOME desktop?** It has only been driven on a virtual display. Also
   never tried: building and pulling images from the window, packets in the window on docker, and
   `scripts/install.sh`.

## To decide

3. **One licence for everything?** `grind` has its prose under CC-BY-4.0 and its examples under MIT, so that
   a lab somebody starts from an example owes nothing. *Until then:* all is GPL-3.0-or-later, as before.
4. **Code from `grind`.** The licence list, its test and the About page are adapted from there, where they are
   AGPL-3.0-or-later. They are here under GPL-3.0-or-later, which only the holder of the copyright can
   grant. Is that right?
5. **Should what we publish be attested?** `grind` attests the files and images of its releases, so that
   anyone can check where they were built. *Until then:* packages and images are not attested.
6. **Is it time for a release?** Packages exist only as CI artifacts, which need a GitHub login and expire.
7. **Is the macOS check worth its wait?** GitHub often has no runner, and a newer push cancels the job, which
   then makes the whole run look failed. It could run weekly instead.
8. **A fixed Rust version?** `grind` fixes it in `rust-toolchain.toml` and Dependabot moves it. *Until then:*
   CI takes the newest stable, so a new lint can fail a change that did not cause it.

9. **How far should the exam practice go?** [ccna-practice.md](ccna-practice.md) lists what is missing. Port
   security, DHCP snooping and a DHCP relay are possible with what is in Debian. Rapid spanning tree is
   not in the kernel, and `mstpd` is not in Debian. LACP would need cables without the engine's bridge.
10. **Is the note about Cisco's trademarks good enough?** It says there is no affiliation and why the names
   appear. No lawyer has looked at it. *Until then:* the names are only in that guide, in the README's link to it,
   and in this list.

## What next

11. **Which comes first?** More kinds of device (a proxy, LDAP), larger networks that look real, or
   the views of the network's state in [shells/gtk.md](shells/gtk.md)? Larger networks need nothing new and
   teach the most, so they are the suggestion.
12. **Where would Envoy come from?** It is not in Debian. HAProxy and nginx are.

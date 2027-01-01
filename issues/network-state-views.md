<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# The window shows why something does not answer, and what changed

## Problem

The window shows addresses, one path at a time, and packets. Whether the routers know each other, what
changed and when, and where traffic flows has to be asked in a terminal.

## Proposal

The views sketched in `doc/shells/gtk.md` under "Showing the state of the network", with the rules given there,
one view at a time, in this order.

## To do

- [ ] Routing: who is whose neighbour, and the routes a node really has, asked in `engine`.
- [ ] The same on the command line, with its rows in `doc/cli-parity.md`.
- [ ] Routing in the window, with a switch between the views, and the real routes in the inspector.
- [ ] What happened: the differences between two answers of the above.
- [ ] Traffic: the counters of `ip -j -s link`, twice, and the difference.

## Caveats

- `doc/shells/gtk.md` calls these suggestions. Question each view before building it.
- Nodes are only asked while a view that needs it is open.

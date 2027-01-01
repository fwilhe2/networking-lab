<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# What only a person can try has been tried

## Problem

The window has been used on a real GNOME desktop, where it works well. Some of it was never tried there, and
no test can: see the gaps in `doc/shells/gtk.md`.

## Proposal

One list to work through. What is done leaves those gaps in the same commit.

## To do

- [ ] Build the images from the window. It shows which command runs, and the lab starts afterwards.
- [ ] Pull the images from the window, on a system that has none.
- [ ] Look at packets in the window, on docker.
- [ ] `scripts/install.sh` on a real system: both programs start, and the window is in the overview.

## Caveats

- What fails is an issue of its own, not a note here.

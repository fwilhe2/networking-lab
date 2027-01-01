<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Anyone can check where an image or a package was built

## Problem

The images at `ghcr.io/fwilhe2` and the packages carry nothing that says this repository's CI built them.

## Proposal

Decided on 2027-01-01: attest both, with GitHub's `actions/attest-build-provenance`, as `fwilhe2/grind` does.
Then `gh attestation verify oci://ghcr.io/fwilhe2/networking-lab-base:trixie -R fwilhe2/networking-lab` answers.

## To do

- [ ] Read the action's licence, and name it by commit (`CLAUDE.md`).
- [ ] Images: the `publish` job of `.github/workflows/images.yml` attests the digest of each tag it moves, with
      `id-token: write` and `attestations: write` for that job only.
- [ ] Say in the README how to check one, after having done it.
- [ ] Packages: attested by the workflow that releases them, once there is one.

## Caveats

- There is no release yet, by decision, so the packages wait.

<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Nothing here names Cisco or the CCNA

## Problem

`doc/ccna-practice.md` and the README's link to it name a vendor's exam. A note about trademarks explains why,
and no lawyer has looked at it.

## Proposal

Decided on 2027-01-01: the names go. The guide is about networking exams in general, and needs no note.

## To do

- [ ] Rename `doc/ccna-practice.md`, for example to `doc/exam-practice.md`, and follow every link to it
      (`grep -rn ccna`).
- [ ] Take out the names, the note and the link to the vendor's page. Keep that there are no exam questions.
- [ ] The guide also names HSRP and CDP as "protocols that only one maker has". Decide whether they stay.
- [ ] The README's sentence, and the rule in `CLAUDE.md`.

## Caveats

- The names stay in git's history.

---
name: new-issue
description: Create a new issue as a Markdown file in issues/. Interviews the user about what they want, challenges assumptions against the repository and its rules, then writes issues/<slug>.md. Use when the user asks to file, open, create or write up an issue, a ticket, or "something to do later".
---

# Create a new issue

Issues are files in `issues/`, one each, deleted by the commit that finishes them (`CLAUDE.md`, *Working here*).
This skill turns what the user has in mind into one.

## 1. Ask what they want

If the request already says what the issue is, restate it in one sentence and go on. Otherwise ask, with
`AskUserQuestion` where the answers are choices and in plain text where they are not:

- What is wrong or missing, as someone who runs a lab would notice it?
- Where: the topology, a running lab, the command line, the window, the images, the exercises? Which engine?
- What would done look like?

Ask at most two or three questions per round, and stop once the answers would not change the issue.

## 2. Look before writing

Read what the issue touches, so that it states facts and not guesses:

- `ls issues/`: is there one already? Then offer to update it instead.
- The code and `doc/` for the area: what exists, what is half-built, what was decided against. `doc/design.md` has
  the reasons, the answered questions (section 9) and the known gaps (section 10), `doc/shells/gtk.md` the
  window's promises and gaps, and the top of `engine/src/render.rs` how the engines differ.

## 3. Challenge it

Before writing, say plainly where the request runs into something, and ask how to resolve it:

- **Is it already there?** Partly built, behind another name, or possible with `run`, `files` or `image` in the
  topology.
- **Does it break a rule in `CLAUDE.md`?** No I/O and no engine in `core`, no rule in a shell, Debian stable and
  never Alpine, nothing from other makers, never change what the user did not ask about.
- **Does it bring new terms?** A crate, tool, action or image needs its licence read, and anything unusual is the
  user's decision.
- **Is it a facts problem first?** What an engine, the kernel or FRR does has to be tried in a real lab, on podman
  and docker, before code relies on it. An untried claim says so in the issue.
- **Is it smaller or larger than it sounds?** IPv4 and IPv6, both engines, the command line and the window, a row
  in `doc/cli-parity.md`, a line in `examples/sample.sh`, an exercise. Say which of these it really needs.
- **Is the stated fix the real problem?** Ask what the user was doing when they hit it.
- **One issue or two?** Split anything with independent parts.

Disagree when there is reason to, and give the reason. Once the scope is agreed, summarise the issue in a few
lines and ask for a go-ahead before writing the file.

## 4. Write it

`issues/<slug>.md`, the slug short, lowercase and hyphenated. Shape:

```markdown
<!--
SPDX-FileCopyrightText: <year> Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# <Title: what will be true when it is done>

## Problem

What is wrong or missing today, with a file or section for every claim.

## Proposal

What to build, and the decisions it needs, each named as one.

## To do

- [ ] Steps in the order they land: facts and decisions first, then core, engine, command line, window,
      and with each its tests and docs.

## Caveats

What could go wrong, what is out of scope, and what was decided against.
```

Write it in the plain style of the other docs, with nothing about the conversation. Show the user the path and ask
whether to commit it. Commit only that file (`git add issues/<slug>.md`), and push.

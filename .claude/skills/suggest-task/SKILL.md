---
name: suggest-task
description: "Survey issues/ and suggest what to work on next, sized to the time, attention and tokens the user has: a quick win, a medium piece, or a large task, each with its next concrete step and what it needs from the user. Treats an issue as a proposal, not a decision, and suggests scoping where one is undecided. Read-only. Use when the user asks what to do next, what to work on, for a quick win, for something bigger, or how to use the time or tokens they have."
---

# Suggest a task

The user wants the most out of a session: sometimes a quick win that needs little attention, sometimes a large
piece of work while there is time for it. This skill reads `issues/` and the repository, and proposes a few tasks
of different sizes. The user picks.

**An issue is a proposal, not a decision**, except where it says what was decided and when. Treat the rest of its
*Proposal* as open to question, and suggest scoping it first when it is undecided or too large.

The skill changes nothing: it ticks no boxes, edits no issues and starts no work. Bringing the files up to date is
`/tidy-issues`.

## 0. What the user has

Read the request for a size: "quick", "something small", "I have the evening", "while I'm away". Away means work that
needs no decisions on the way. If nothing is said, suggest one task for each size. Do not ask.

```sh
ls issues/ && date +%F
git log --since='14 days ago' --format='%as %s' -- issues/      # what moved recently
gh run list --branch main --limit 10                            # is anything red?
gh pr list --author app/dependabot                              # is anything waiting?
```

## 1. Read every issue and size its next step

Read each file whole, and note:

- **Progress.** Closing a nearly finished issue is worth more than starting another.
- **The next step:** the first open box that can be done now. A large issue often has a small first step, such as
  a fact to try in a real lab, a decision, or one example. Suggest that slice, not the whole issue.
- **Decided or not.** "Decide …" in the next box means a **scoping session** with the user: little code, but their
  attention. It can also end with the issue deleted.
- **Size**, from what the remaining boxes touch:
  - **S:** one crate or the docs, no real lab. Under an hour.
  - **M:** `core`, `engine` and the command line, or the window alone, with a test on real engines. A session.
  - **L:** a new kind of node, an image, or something in the topology that every shell has to show. Several
    sessions, and only worth starting with time to reach a commit that stands on its own.

  What makes it larger than it looks: IPv4 and IPv6, podman and docker, a row in `doc/cli-parity.md`, a line in
  `examples/sample.sh`, the drawing, publishing an image.
- **What it needs from the user:** nothing, a decision, a look at a real desktop, or an account.
- **Blocked:** on another issue, a release, or a date. Do not suggest blocked work. Name the block if it is about to
  clear.

Outside `issues/`, these give quick wins: a red check on main, a waiting Dependabot pull request, and the known gaps in
`doc/design.md` (section 10) and `doc/shells/gtk.md`.

## 2. Rank

Within each size, prefer

1. what finishes an issue or unblocks another,
2. what the user can leave alone,
3. what someone who runs a lab would notice, over internal work,
4. what moved recently.

`doc/design.md`, section 8, marks what the maintainer wants first. Rank lower what is undecided, unless the task is the
scoping itself.

## 3. Suggest

At most three suggestions of the size asked for, or one of each size. For each, a few lines:

- **The task:** the issue and the slice.
- **Size:** S, M or L, and why.
- **Needs from you:** nothing, a decision (name it), or a look at something.
- **Done means:** the commit it ends with, and the boxes it ticks.

Then briefly **Scope first**, the issues to question before anyone builds them, each with its question, and **Waiting**,
what is blocked and on what.

Finish with `AskUserQuestion`: which one to start, the recommended one first, or none. If one is chosen, read its issue
again and start it under the rules in `CLAUDE.md`. Scoping starts as a conversation, not as code.

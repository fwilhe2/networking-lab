---
name: tidy-issues
description: Clean up issues/. Checks every open To-do box against the code, git history and CI, ticks what is done, drops what no longer applies, corrects stale facts, deletes finished or obsolete issues, and asks the user only for decisions the repository cannot answer. Use when the user asks to clean up, tidy, review, prune or go through the issues, or asks which issues are done or still relevant.
---

# Tidy the issues

A box in `issues/` is ticked by the commit that did the work, and the commit that finishes an issue deletes the
file (`CLAUDE.md`, *Working here*). Work lands without that happening, and boxes outlive their reasons. This skill
brings the files back in line with the repository.

**Settle everything the repository can answer yourself.** Ask only for a judgment, or a fact you cannot get: a
decision about the product, something seen on a real desktop, dropping something the user asked for. Bring
evidence to every question.

Implementing is out of scope. A box that is open and still relevant stays open, even when it looks small.

## 0. Where things stand

```sh
git fetch -q && git status -sb             # up to date; leave others' changes alone
ls issues/ && date +%F
```

With arguments, tidy only the issues named. Otherwise tidy all of them.

## 1. Sort the open boxes

Read each file whole. Then decide for each `- [ ]`, from evidence:

- **Done.** The thing it names exists and does what the box says. Look at `git log --oneline -- <paths>`,
  `git log -S'<identifier>'`, `grep -rn` for the function, test, file, option or line in the docs, and
  `gh run list --workflow <file>` for a workflow that should have run. Run the named test if the box claims that
  one passes. A test in `cli/tests/engine.rs` proves nothing without `NETWORKING_LAB_TEST_ENGINE`.
  Tick it, and add the evidence. Partly done: say what is done in the box, and leave it open.
- **No longer applies.** What it is about is gone, a later decision rules it out, or another issue covers it.
  Delete the box and give the reason in the commit message. If the reason matters later, add a line to *Caveats*.
- **Due.** A review with a date or a delay. Find its start with
  `git log --format='%as %h' -S'<words of the box>' -- issues/<file> | tail -1`. Not due yet: leave it and report the
  date. Due: gather what it asks about, and settle it if that answers it.
- **Open.** Still relevant and not done. Leave it, and correct stale facts in it.

## 2. Check the facts

- Every path, test, function and section the issue cites still exists. Update what moved. For what is gone, decide
  what that means for the issue.
- The *Problem* is still true. If it was solved some other way, the issue is finished.
- The gaps in `doc/design.md` (section 10) and `doc/shells/gtk.md` agree with the issue.

## 3. Decide the issue as a whole

- **Every box ticked:** delete the file.
- **Problem no longer true**, or ruled out: delete the file, with the evidence in the commit message.
- **Two issues on the same ground:** merge the open boxes into one and delete the other.
- When deleting, follow every reference: `grep -rn '<slug>' --exclude-dir=target --exclude-dir=.git .`

## 4. Ask once, in one batch

Collect the questions that remain and ask with `AskUserQuestion`, at most four per call. Each stands on its own:
the issue's name, the evidence in a sentence, the choices, the recommended one first. Never ask what the
repository answered. Then apply the answers.

## 5. Commit and report

- One commit per issue changed, saying what happened and the evidence. Stage paths explicitly
  (`git add issues/<file>` or `git rm`), and push.
- Report a short table, one row per issue: ticked, dropped, deleted or unchanged, and the next date a review is due.

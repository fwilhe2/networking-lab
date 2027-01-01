<!--
SPDX-FileCopyrightText: 2027 Florian Wilhelm

SPDX-License-Identifier: CC-BY-4.0
-->

# What was taken out of the topology can be taken out of the running lab

## Problem

Take a cable out of a lab that runs, with `disconnect`, and make its nodes again with `up --recreate NODE`. The
cable's network stays. `status` and `up` say "is there but not in the topology", and then `up` gives a hint that
does not help: "`up --recreate NODE` makes one again from the topology" (`cli/src/main.rs`).

From reading `engine/src/lab.rs`, two more cases are like it. They are not tried yet:

- **A node that was deleted.** `drift` reports its container, and `up --recreate` with its name refuses, because
  there is "no node called" that in the topology.
- **A link whose subnet was changed.** `bring_up` makes a network only when none has its name, so making the nodes
  again leaves them on the old subnet.

What helps today is to remove everything: `down`, or `up --recreate` without a name. The window is the same: its
dialog about differences offers "Start Missing" and "Start Over" (`ui_gtk/src/window.rs`).

## Proposal

`up --prune` removes the lab's containers and networks that the topology no longer has, after asking, and then does
what `up` does. The nodes that stay keep running.

Decisions:

- **A flag, or part of `--recreate NODE`?** A flag is better: whoever names one node has not asked to remove another.
- **A changed subnet.** The network can only be replaced when nothing is attached, so all nodes on it have to be made
  again. Either `--recreate` does that when all of them are named, or the message says to start the whole lab over.

## To do

- [ ] Try the two untried cases on podman and docker, and correct *Problem*.
- [ ] Decide the two questions above.
- [ ] `engine`: a function on `Lab` that removes what the plan does not have, tested with the stub engine. Containers
      go before networks. A network that a remaining node is still attached to is left, and the message names the node.
- [ ] Command line: the flag, which asks unless `--yes` is given, and a row in `doc/cli-parity.md`.
- [ ] The hint after `up` fits what differs: `--recreate` for a node that changed, `--prune` for what is left over.
- [ ] The window: the dialog about differences offers it too.
- [ ] A real lab in `cli/tests/engine.rs`: take out a cable and a node, and end with "Matches the topology".

## Caveats

- Only objects with the lab's label are removed, and never without asking (`doc/design.md`, OQ-1). A plain `up` goes
  on leaving them alone.
- A container that is removed takes along what was changed inside it, so the question names each one.
- Attaching a new cable to a node that runs, without making it again, is another matter and not part of this.

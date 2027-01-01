<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: CC-BY-4.0
-->

# CLI parity

Whatever a window can do, the command line can do. Every public method of `App` (the document)
and `Lab` (what runs) has a row here that names its command, or says why it has none.
`cli/tests/parity.rs` compares the rows with the code.

## The document

- `App::new`: every command that takes a file, and `networking-lab new`, start with one.
- `App::create`: `networking-lab new FILE [--name NAME]`
- `App::open`: every command that takes a file, `networking-lab plan FILE` for one.
- `App::text`: what every edit writes back to the file, `networking-lab add FILE NODE` for one.
- `App::mark_saved`: called after every edit is written, `networking-lab add FILE NODE` for one.
- `App::is_dirty`: decides whether an edit is written, `networking-lab set FILE NODE` for one.
- `App::apply`: `networking-lab add`, `remove`, `rename`, `move`, `connect`, `attach`, `detach`, `disconnect`
- `App::apply_all`: `networking-lab set` (kind, IP versions, routing, DHCP, commands, priority) and `set-link`
  (subnets, VLANs, addresses), where several options undo as one.
- `App::undo`: `networking-lab --session S undo FILE`
- `App::redo`: `networking-lab --session S redo FILE`
- `App::can_undo`: `networking-lab --format json` with any edit.
- `App::can_redo`: `networking-lab --format json` with any edit.
- `App::topology`: not exposed, the file itself is the topology as text.
- `App::plan`: `networking-lab plan FILE` and `networking-lab files FILE NODE [PATH]`
- `App::session`: `networking-lab --session S` writes one after every edit.
- `App::restore_session`: `networking-lab --session S` reads one before every edit.
- `App::observe`: not exposed, it tells a window to repaint and a command ends before that matters.

## The lab

- `Lab::new`: every command that takes a lab, `networking-lab status LAB` for one.
- `Lab::list`: `networking-lab status`
- `Lab::name`: `networking-lab --format json status LAB`
- `Lab::engine`: `networking-lab --format json status LAB`
- `Lab::observe`: `networking-lab status LAB`
- `Lab::foreign`: `networking-lab status LAB --foreign`
- `Lab::up`: `networking-lab up FILE`
- `Lab::recreate`: `networking-lab up FILE --recreate [NODE...]`
- `Lab::prune`: `networking-lab up FILE --prune [--recreate NODE...]`
- `Lab::build`: `networking-lab build [IMAGE]`
- `Lab::down`: `networking-lab down LAB`
- `Lab::check`: `networking-lab check FILE [--wait SECONDS]`
- `Lab::path`: `networking-lab path FILE FROM TO`
- `Lab::unplug`: `networking-lab unplug FILE LINK [NODE]`
- `Lab::plug`: `networking-lab plug FILE LINK [NODE]`
- `Lab::packets`: `networking-lab packets FILE [NODE COMMAND...]`
- `Lab::watch`: `networking-lab watch LAB`
- `Lab::inspect_node`: `networking-lab inspect LAB NODE`
- `Lab::exec_command`: `networking-lab exec LAB NODE [COMMAND...]`
- `Lab::logs_command`: `networking-lab logs LAB NODE [--follow]`

## Beyond these

* `Command::ALL`: `networking-lab commands`
* `third_party::components` and `notices`: `networking-lab licences [--list]`
* `render` and `Artifact::script`: `networking-lab render FILE` and `networking-lab up FILE --dry-run`
* `engine::read_log`: `networking-lab log`

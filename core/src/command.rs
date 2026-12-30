// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every verb a person can ask for by name, as data.
//!
//! Each shell builds its menus, palette or subcommands from [`Command::ALL`] and has a test
//! that fails when one is missing, so a verb cannot be added to one shell and forgotten in
//! another. Shortcuts are not here: a key is a platform convention and belongs to the shell.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Menu {
    File,
    Edit,
    Lab,
    Node,
}

macro_rules! commands {
    ($($variant:ident $menu:ident $id:literal $label:literal $summary:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Command { $($variant,)* }

        impl Command {
            /// In menu order.
            pub const ALL: &[Command] = &[$(Command::$variant,)*];

            pub fn menu(self) -> Menu {
                match self { $(Command::$variant => Menu::$menu,)* }
            }
            /// Stable: a palette searches it, and the CLI's subcommand has the same name.
            pub fn id(self) -> &'static str {
                match self { $(Command::$variant => $id,)* }
            }
            pub fn label(self) -> &'static str {
                match self { $(Command::$variant => $label,)* }
            }
            pub fn summary(self) -> &'static str {
                match self { $(Command::$variant => $summary,)* }
            }
        }
    };
}

commands! {
    New        File "new"        "New"            "Start an empty topology";
    Undo       Edit "undo"       "Undo"           "Take back the last edit";
    Redo       Edit "redo"       "Redo"           "Repeat the edit just undone";
    Add        Edit "add"        "Add Node"       "Add a host, a router, a server or a switch";
    Remove     Edit "remove"     "Remove Node"    "Remove a node and its cables";
    Rename     Edit "rename"     "Rename Node"    "Give a node another name";
    Set        Edit "set"        "Node Settings"  "Change a node's image, routing, routes or files";
    Move       Edit "move"       "Move Node"      "Place a node on the canvas";
    Connect    Edit "connect"    "Connect"        "Join nodes with a cable";
    Attach     Edit "attach"     "Attach"         "Add a node to a link";
    Detach     Edit "detach"     "Detach"         "Take a node off a link";
    Disconnect Edit "disconnect" "Remove Link"    "Remove a link";
    SetLink    Edit "set-link"   "Link Settings"  "Change a link's subnets, addresses or VLANs";
    Plan       Lab  "plan"       "Show Plan"      "Show addresses, routes and problems";
    Render     Lab  "render"     "Show Commands"  "Show the engine commands as a script";
    Up         Lab  "up"         "Start Lab"      "Start the lab";
    Down       Lab  "down"       "Stop Lab"       "Remove the lab's containers and networks";
    Status     Lab  "status"     "Status"         "Show what is running and how it differs from the plan";
    Check      Lab  "check"      "Check"          "Ping between all nodes over IPv4 and IPv6";
    Unplug     Lab  "unplug"     "Unplug"         "Pull a link's cables out of the running lab";
    Plug       Lab  "plug"       "Plug In"        "Put a link's cables back";
    Packets    Lab  "packets"    "Watch Packets"  "Show packets travel through the lab, and their layers";
    Watch      Lab  "watch"      "Watch"          "Follow changes as they happen";
    Log        Lab  "log"        "Command Log"    "List the engine commands that were run";
    Build      Lab  "build"      "Build Images"   "Build the project's images";
    Exec       Node "exec"       "Terminal"       "Open a terminal on a node, or run a command there";
    Path       Node "path"       "Show Path"      "Show which way packets go to another node, and where they stop";
    Inspect    Node "inspect"    "Inspect"        "Show everything the engine knows about a node";
    Logs       Node "logs"       "Logs"           "Show a node's output";
    Files      Node "files"      "Files"          "Show the files placed in a node";
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique() {
        let ids: HashSet<_> = Command::ALL.iter().map(|c| c.id()).collect();
        assert_eq!(ids.len(), Command::ALL.len());
    }
}

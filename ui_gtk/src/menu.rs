// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! How everything a person can ask for is reached in this window, as data.
//!
//! [`place`] has no catch-all, so a verb added to the core does not compile here until someone
//! decides where it goes.

use libadwaita::gtk::gdk::{Key, ModifierType};
use networking_lab_core::{Command, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Behind ☰.
    Primary,
    /// The menu of a node, by right click and in the inspector.
    Node,
    /// The menu of a link, and buttons in its inspector.
    Link,
    /// A button that is always there.
    Button,
    /// Not a menu entry, because the thing itself is there to be touched. Says how.
    Direct(&'static str),
}

pub fn place(command: Command) -> Place {
    use Place::*;
    match command {
        Command::New | Command::Plan | Command::Render | Command::Check | Command::Build => Primary,
        Command::Exec | Command::Logs | Command::Files | Command::Inspect => Node,
        Command::Path => Node,
        Command::Packets => Button,
        Command::Unplug | Command::Plug => Link,
        Command::Rename | Command::Remove => Node,
        Command::Undo | Command::Redo | Command::Up | Command::Down | Command::Log => Button,
        Command::Add => Direct("the Host, Router, Server and Switch buttons, or H, R, S and L"),
        Command::Move => Direct("drag a node, or press an arrow key"),
        Command::Connect => Direct("drag from the dot on a node to another node"),
        Command::Attach => Direct("drag from the dot on a node to a link"),
        Command::Detach => Direct("the button beside a node in the inspector of a link"),
        Command::Disconnect => Direct("select a link and press Delete"),
        Command::Set => Direct("select a node; the inspector changes it"),
        Command::SetLink => Direct("select a link; the inspector changes it"),
        Command::Status => Direct("under the title, and under each node"),
        Command::Watch => Direct("the window always follows the lab"),
    }
}

/// The verbs of a window rather than of a lab. The command line has no use for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    Open,
    Save,
    SaveAs,
    Fit,
    ZoomIn,
    ZoomOut,
    Inspector,
    Shortcuts,
    About,
    Close,
}

impl Own {
    pub const ALL: [Own; 10] = [
        Own::Open,
        Own::Save,
        Own::SaveAs,
        Own::Fit,
        Own::ZoomIn,
        Own::ZoomOut,
        Own::Inspector,
        Own::Shortcuts,
        Own::About,
        Own::Close,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Lab(Command),
    Own(Own),
}

impl Verb {
    /// Everything that is an action of the window.
    pub fn all() -> Vec<Verb> {
        let lab = Command::ALL.iter().filter(|c| !matches!(place(**c), Place::Direct(_)));
        lab.map(|c| Verb::Lab(*c)).chain(Own::ALL.map(Verb::Own)).collect()
    }

    /// The name of its action, in the group `win`.
    pub fn id(self) -> &'static str {
        match self {
            Verb::Lab(c) => c.id(),
            Verb::Own(Own::Open) => "open",
            Verb::Own(Own::Save) => "save",
            Verb::Own(Own::SaveAs) => "save-as",
            Verb::Own(Own::Fit) => "fit",
            Verb::Own(Own::ZoomIn) => "zoom-in",
            Verb::Own(Own::ZoomOut) => "zoom-out",
            Verb::Own(Own::Inspector) => "inspector",
            Verb::Own(Own::Shortcuts) => "shortcuts",
            Verb::Own(Own::About) => "about",
            Verb::Own(Own::Close) => "close",
        }
    }

    /// With an ellipsis when it asks for something first.
    pub fn label(self) -> &'static str {
        match self {
            Verb::Lab(Command::New) => "New…",
            Verb::Lab(Command::Rename) => "Rename",
            Verb::Lab(Command::Remove) => "Remove",
            Verb::Lab(Command::Path) => "Show Path…",
            Verb::Lab(c) => c.label(),
            Verb::Own(Own::Open) => "Open…",
            Verb::Own(Own::Save) => "Save",
            Verb::Own(Own::SaveAs) => "Save As…",
            Verb::Own(Own::Fit) => "Fit Drawing to Window",
            Verb::Own(Own::ZoomIn) => "Zoom In",
            Verb::Own(Own::ZoomOut) => "Zoom Out",
            Verb::Own(Own::Inspector) => "Inspector",
            Verb::Own(Own::Shortcuts) => "Keyboard Shortcuts",
            Verb::Own(Own::About) => "About Networking Lab",
            Verb::Own(Own::Close) => "Close Window",
        }
    }

    /// GNOME's own where it has one.
    pub fn accels(self) -> &'static [&'static str] {
        match self {
            Verb::Lab(Command::New) => &["<Control>n"],
            Verb::Lab(Command::Undo) => &["<Control>z"],
            Verb::Lab(Command::Redo) => &["<Control><Shift>z"],
            Verb::Lab(Command::Up) => &["<Control>r"],
            Verb::Lab(Command::Down) => &["<Control><Shift>r"],
            Verb::Lab(Command::Check) => &["<Control>k"],
            Verb::Lab(Command::Log) => &["<Control>l", "<Control><Shift>l"],
            Verb::Lab(Command::Exec) => &["<Control>t"],
            Verb::Lab(Command::Rename) => &["F2"],
            Verb::Lab(_) => &[],
            Verb::Own(Own::Open) => &["<Control>o"],
            Verb::Own(Own::Save) => &["<Control>s"],
            Verb::Own(Own::SaveAs) => &["<Control><Shift>s"],
            Verb::Own(Own::Fit) => &["<Control>0"],
            Verb::Own(Own::ZoomIn) => &["<Control>plus", "<Control>equal"],
            Verb::Own(Own::ZoomOut) => &["<Control>minus"],
            Verb::Own(Own::Inspector) => &["F9"],
            Verb::Own(Own::Shortcuts) => &["<Control>question"],
            Verb::Own(Own::About) => &[],
            Verb::Own(Own::Close) => &["<Control>w"],
        }
    }

    /// Those left while a terminal has the keyboard. Control and a letter means something to a shell,
    /// and Ctrl+R there must not start a lab.
    pub fn accels_in_terminal(self) -> Vec<&'static str> {
        self.accels().iter().copied().filter(|a| a.starts_with("<Control><Shift>")).collect()
    }
}

/// Behind ☰, top to bottom.
pub const PRIMARY: [&[Verb]; 4] = [
    &[Verb::Lab(Command::New), Verb::Own(Own::Save), Verb::Own(Own::SaveAs)],
    &[Verb::Lab(Command::Plan), Verb::Lab(Command::Render), Verb::Lab(Command::Check)],
    &[Verb::Lab(Command::Build)],
    &[Verb::Own(Own::Shortcuts), Verb::Own(Own::About)],
];

pub const LINK: [&[Verb]; 1] = [&[Verb::Lab(Command::Unplug), Verb::Lab(Command::Plug)]];

pub const NODE: [&[Verb]; 2] = [
    &[
        Verb::Lab(Command::Exec),
        Verb::Lab(Command::Path),
        Verb::Lab(Command::Logs),
        Verb::Lab(Command::Files),
        Verb::Lab(Command::Inspect),
    ],
    &[Verb::Lab(Command::Rename), Verb::Lab(Command::Remove)],
];

/// What a key does while the drawing has the focus. In a text field the same keys are text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasKey {
    Add(Kind),
    /// To another node.
    Path,
    /// Watch packets, or stop.
    Packets,
    /// Play or pause them.
    Play,
    /// Hops on or back.
    Step(isize),
    /// In steps of the grid.
    Nudge(f64, f64),
    Remove,
    Open,
    Cancel,
}

/// The letter that adds a node. A server had the S first, and a switch is what a LAN is made of.
pub fn letter(kind: Kind) -> char {
    match kind {
        Kind::Host => 'H',
        Kind::Router => 'R',
        Kind::Server => 'S',
        Kind::Switch => 'L',
    }
}

pub fn canvas_key(key: Key, mods: ModifierType) -> Option<CanvasKey> {
    if mods.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK) {
        return None;
    }
    let step = if mods.contains(ModifierType::SHIFT_MASK) { 5.0 } else { 1.0 };
    let kind =
        key.to_unicode().and_then(|c| Kind::ALL.into_iter().find(|k| letter(*k) == c.to_ascii_uppercase()));
    if let Some(kind) = kind {
        return Some(CanvasKey::Add(kind));
    }
    Some(match key {
        Key::p | Key::P => CanvasKey::Path,
        Key::w | Key::W => CanvasKey::Packets,
        Key::space => CanvasKey::Play,
        Key::comma => CanvasKey::Step(-1),
        Key::period => CanvasKey::Step(1),
        Key::Left | Key::KP_Left => CanvasKey::Nudge(-step, 0.0),
        Key::Right | Key::KP_Right => CanvasKey::Nudge(step, 0.0),
        Key::Up | Key::KP_Up => CanvasKey::Nudge(0.0, -step),
        Key::Down | Key::KP_Down => CanvasKey::Nudge(0.0, step),
        Key::Delete | Key::KP_Delete | Key::BackSpace => CanvasKey::Remove,
        Key::Return | Key::KP_Enter => CanvasKey::Open,
        Key::Escape => CanvasKey::Cancel,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_in_the_menu_it_belongs_to_and_in_no_other() {
        for c in Command::ALL {
            let count = |menu: &[&[Verb]]| menu.concat().iter().filter(|v| **v == Verb::Lab(*c)).count();
            let want = match place(*c) {
                Place::Primary => (1, 0, 0),
                Place::Node => (0, 1, 0),
                Place::Link => (0, 0, 1),
                Place::Button | Place::Direct(_) => (0, 0, 0),
            };
            assert_eq!((count(&PRIMARY), count(&NODE), count(&LINK)), want, "{}", c.id());
        }
    }

    #[test]
    fn ids_and_accelerators_are_used_once() {
        let all = Verb::all();
        for (i, v) in all.iter().enumerate() {
            assert!(v.id().chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", v.id());
            for w in &all[i + 1..] {
                assert_ne!(v.id(), w.id());
                assert!(!v.accels().iter().any(|a| w.accels().contains(a)), "{} and {}", v.id(), w.id());
            }
        }
    }

    #[test]
    fn a_terminal_keeps_the_keys_a_shell_needs() {
        for v in Verb::all() {
            assert!(v.accels_in_terminal().iter().all(|a| a.starts_with("<Control><Shift>")), "{}", v.id());
        }
        // The way out of it without a pointer.
        assert!(!Verb::Lab(Command::Log).accels_in_terminal().is_empty());
        assert_eq!(Verb::Lab(Command::Up).accels_in_terminal(), [""; 0]);
    }

    #[test]
    fn letters_draw_only_without_control() {
        assert_eq!(canvas_key(Key::r, ModifierType::empty()), Some(CanvasKey::Add(Kind::Router)));
        assert_eq!(canvas_key(Key::s, ModifierType::empty()), Some(CanvasKey::Add(Kind::Server)));
        assert_eq!(canvas_key(Key::L, ModifierType::SHIFT_MASK), Some(CanvasKey::Add(Kind::Switch)));
        assert_eq!(canvas_key(Key::s, ModifierType::CONTROL_MASK), None);
        assert_eq!(canvas_key(Key::r, ModifierType::CONTROL_MASK), None);
        assert_eq!(canvas_key(Key::Up, ModifierType::SHIFT_MASK), Some(CanvasKey::Nudge(0.0, -5.0)));
    }
}

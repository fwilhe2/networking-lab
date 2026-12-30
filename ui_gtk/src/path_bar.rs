// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bar below the drawing while a path is shown: from where to where, and in words what the
//! lines say.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use libadwaita::gtk::{self, prelude::*};
use networking_lab_core::{Family, Topology};
use networking_lab_engine::Path;

use crate::paint::Palette;

const AIM: &str = "Click a node";

struct Line {
    row: gtk::Box,
    text: gtk::Label,
}

pub struct PathBar {
    pub root: gtk::Box,
    from: gtk::DropDown,
    to: gtk::DropDown,
    close: gtk::Button,
    lines: Vec<Line>,
    note: gtk::Label,
    nodes: Rc<RefCell<Vec<String>>>,
    /// Being filled, which is not someone choosing.
    filling: Rc<Cell<bool>>,
}

impl PathBar {
    pub fn new() -> PathBar {
        let root = gtk::Box::builder()
            .css_classes(["osd", "toolbar"])
            .orientation(gtk::Orientation::Vertical)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(14)
            .margin_start(14)
            .margin_end(14)
            .spacing(6)
            .visible(false)
            .build();
        let head = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
        let choice = |label: &str| {
            let choice = gtk::DropDown::from_strings(&[]);
            choice.update_property(&[gtk::accessible::Property::Label(label)]);
            choice
        };
        let (from, to) = (choice("Path from"), choice("Path to"));
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close (Esc)")
            .css_classes(["flat", "circular"])
            .build();
        head.append(&from);
        head.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        head.append(&to);
        head.append(&close);
        root.append(&head);

        let text = || {
            gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(70)
                .css_classes(["numeric"])
                .selectable(false)
                .build()
        };
        let lines = Family::ALL.map(|family| {
            let sample = gtk::DrawingArea::builder().content_width(22).content_height(16).build();
            sample.set_draw_func(move |_, cr, w, h| {
                // The bar is dark in both styles.
                Palette::of(true).family(family).set(cr);
                cr.set_line_width(4.0);
                cr.move_to(2.0, f64::from(h) / 2.0);
                cr.line_to(f64::from(w) - 2.0, f64::from(h) / 2.0);
                let _ = cr.stroke();
            });
            let row = gtk::Box::builder().spacing(8).margin_start(8).margin_end(8).visible(false).build();
            let name = gtk::Label::builder().label(family.to_string()).css_classes(["heading"]).build();
            let text = text();
            row.append(&sample);
            row.append(&name);
            row.append(&text);
            root.append(&row);
            Line { row, text }
        });
        let note = text();
        note.set_xalign(0.5);
        root.append(&note);
        PathBar {
            root,
            from,
            to,
            close,
            lines: lines.into(),
            note,
            nodes: Rc::default(),
            filling: Rc::default(),
        }
    }

    pub fn connect(&self, chosen: impl Fn() + 'static, closed: impl Fn() + 'static) {
        let chosen = Rc::new(chosen);
        for choice in [&self.from, &self.to] {
            let (chosen, filling) = (chosen.clone(), self.filling.clone());
            choice.connect_selected_notify(move |_| {
                if !filling.get() {
                    chosen();
                }
            });
        }
        self.close.connect_clicked(move |_| closed());
    }

    /// Shows the bar with a start and no end yet.
    pub fn open(&self, nodes: &[String], from: &str) {
        self.filling.set(true);
        let names: Vec<&str> = nodes.iter().map(String::as_str).collect();
        self.from.set_model(Some(&gtk::StringList::new(&names)));
        self.from.set_selected(nodes.iter().position(|n| n == from).unwrap_or(0) as u32);
        let with_aim: Vec<&str> = std::iter::once(AIM).chain(names).collect();
        self.to.set_model(Some(&gtk::StringList::new(&with_aim)));
        self.to.set_selected(0);
        self.nodes.replace(nodes.to_vec());
        self.filling.set(false);
        self.say("Where should it go? Click a node, or choose it here.");
        self.root.set_visible(true);
    }

    /// Whether the next node that is clicked is where the path goes.
    pub fn aims(&self) -> bool {
        self.root.is_visible() && self.to.selected() == 0
    }

    pub fn aim_at(&self, node: &str) {
        if let Some(at) = self.nodes.borrow().iter().position(|n| n == node) {
            self.to.set_selected(at as u32 + 1);
        }
    }

    /// The two nodes, once both are chosen.
    pub fn ends(&self) -> Option<(String, String)> {
        let nodes = self.nodes.borrow();
        let from = nodes.get(self.from.selected() as usize)?;
        let to = nodes.get((self.to.selected() as usize).checked_sub(1)?)?;
        Some((from.clone(), to.clone()))
    }

    /// Whether it still speaks of the nodes there are.
    pub fn fits(&self, topology: &Topology) -> bool {
        !self.root.is_visible() || self.nodes.borrow().iter().eq(topology.nodes.keys())
    }

    fn say(&self, note: &str) {
        self.lines.iter().for_each(|l| l.row.set_visible(false));
        self.note.set_text(note);
        self.note.set_visible(true);
    }

    pub fn wait(&self) {
        self.say("Looking…");
    }

    pub fn show(&self, answer: &Result<Vec<Path>, String>) {
        let paths = match answer {
            Ok(paths) => paths,
            Err(e) => return self.say(e),
        };
        self.note.set_visible(false);
        for (line, family) in self.lines.iter().zip(Family::ALL) {
            let path = paths.iter().find(|p| p.family == family);
            line.row.set_visible(path.is_some());
            line.text.set_text(&path.map(in_words).unwrap_or_default());
        }
    }
}

/// What the line of one IP version says, for those who cannot see it or its colour.
fn in_words(path: &Path) -> String {
    let mut out = path.from.clone();
    for hop in &path.hops {
        let name = match (&hop.node, hop.address) {
            (Some(n), _) => n.clone(),
            (None, Some(a)) => a.to_string(),
            (None, None) => "no answer".into(),
        };
        out += &format!(" → {name}");
    }
    match (&path.reason, path.hops.last().and_then(|h| h.ms)) {
        (Some(reason), _) => format!("{out} ✗ {reason}"),
        (None, Some(ms)) => format!("{out}, {ms:.2} ms"),
        (None, None) => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_engine::Hop;

    #[test]
    fn a_path_can_be_read() {
        let hop = |node: Option<&str>, address: Option<&str>| Hop {
            node: node.map(String::from),
            link: None,
            address: address.map(|a| a.parse().unwrap()),
            ms: Some(0.061),
        };
        let mut path = Path {
            from: "pc1".into(),
            to: "srv".into(),
            family: Family::V4,
            address: "10.0.0.1".parse().unwrap(),
            hops: vec![
                hop(Some("r1"), None),
                hop(None, None),
                hop(None, Some("192.0.2.1")),
                hop(Some("srv"), None),
            ],
            reached: true,
            reason: None,
        };
        assert_eq!(in_words(&path), "pc1 → r1 → no answer → 192.0.2.1 → srv, 0.06 ms");
        path.hops.truncate(1);
        path.reason = Some("r1 has no route to 10.0.0.1".into());
        assert_eq!(in_words(&path), "pc1 → r1 ✗ r1 has no route to 10.0.0.1");
    }
}

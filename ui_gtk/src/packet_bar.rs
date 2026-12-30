// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bar below the drawing while packets are watched: something to send, and the controls of
//! the [`Player`].

use std::cell::RefCell;
use std::rc::Rc;

use libadwaita::gtk::{self, prelude::*};
use networking_lab_core::{Family, Kind, Probe, Topology};

use crate::player::{Player, SPEEDS};

/// What someone does in the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Send,
    Back,
    Toggle,
    On,
    Speed(usize),
    Close,
}

pub struct PacketBar {
    pub root: gtk::Box,
    sends: gtk::Box,
    from: gtk::DropDown,
    what: gtk::DropDown,
    to: gtk::DropDown,
    family: gtk::DropDown,
    pub send: gtk::Button,
    back: gtk::Button,
    toggle: gtk::Button,
    on: gtk::Button,
    speed: gtk::DropDown,
    close: gtk::Button,
    says: gtk::Label,
    nodes: RefCell<Vec<String>>,
}

fn choice(label: &str, of: &[&str]) -> gtk::DropDown {
    let choice = gtk::DropDown::from_strings(of);
    choice.update_property(&[gtk::accessible::Property::Label(label)]);
    choice
}

fn flat(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["flat", "circular"]).build()
}

impl PacketBar {
    pub fn new() -> PacketBar {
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
        let row = || gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
        let from = choice("Send from", &[]);
        let what = choice("What to send", &Probe::ALL.map(Probe::label));
        let to = choice("Send to", &[]);
        let family =
            choice("IP version", &Family::ALL.map(|f| if f == Family::V4 { "IPv4" } else { "IPv6" }));
        let send = gtk::Button::builder().label("Send").css_classes(["suggested-action"]).build();
        let sends = row();
        sends.append(&from);
        sends.append(&what);
        sends.append(&to);
        sends.append(&family);
        sends.append(&send);
        root.append(&sends);

        let back = flat("media-skip-backward-symbolic", "One Hop Back (,)");
        let toggle = flat("media-playback-pause-symbolic", "Pause (Space)");
        let on = flat("media-skip-forward-symbolic", "One Hop On (.)");
        let speed = choice("Speed", &SPEEDS.map(|s| s.0));
        speed.set_selected(1);
        speed.set_tooltip_text(Some("Packets need microseconds. They are shown slowed down"));
        let close = flat("window-close-symbolic", "Close (Esc)");
        let says = gtk::Label::builder()
            .css_classes(["numeric"])
            .width_chars(34)
            .max_width_chars(48)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .build();
        let plays = row();
        for w in [&back, &toggle, &on] {
            plays.append(w);
        }
        plays.append(&says);
        plays.append(&speed);
        plays.append(&close);
        root.append(&plays);
        PacketBar {
            root,
            sends,
            from,
            what,
            to,
            family,
            send,
            back,
            toggle,
            on,
            speed,
            close,
            says,
            nodes: RefCell::default(),
        }
    }

    pub fn connect(&self, act: impl Fn(Does) + 'static) {
        let act = Rc::new(act);
        for (button, does) in [
            (&self.send, Does::Send),
            (&self.back, Does::Back),
            (&self.toggle, Does::Toggle),
            (&self.on, Does::On),
            (&self.close, Does::Close),
        ] {
            let act = act.clone();
            button.connect_clicked(move |_| act(does));
        }
        self.speed.connect_selected_notify(move |s| act(Does::Speed(s.selected() as usize)));
    }

    /// Shows the bar, ready to send from the selected node to a server if there is one.
    pub fn open(&self, topology: &Topology, from: Option<&str>) {
        let nodes: Vec<String> = topology.nodes.keys().cloned().collect();
        let names: Vec<&str> = nodes.iter().map(String::as_str).collect();
        let (from, to) = ends(topology, from);
        for (choice, at) in [(&self.from, from), (&self.to, to)] {
            choice.set_model(Some(&gtk::StringList::new(&names)));
            choice.set_selected(at as u32);
        }
        self.nodes.replace(nodes);
        self.root.set_visible(true);
    }

    /// In a low drawing there is a terminal below, which sends all the same.
    pub fn fit_into(&self, height: i32) {
        self.sends.set_visible(height >= 460);
    }

    /// What it covers of the drawing, from below.
    pub fn covers(&self) -> f64 {
        if !self.is_open() {
            return 0.0;
        }
        f64::from(self.root.measure(gtk::Orientation::Vertical, -1).1)
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    /// Whether it still speaks of the nodes there are.
    pub fn fits(&self, topology: &Topology) -> bool {
        !self.is_open() || self.nodes.borrow().iter().eq(topology.nodes.keys())
    }

    /// The node to send from, and the command. Or why there is none.
    pub fn wants(&self) -> Result<(String, Vec<String>), String> {
        let nodes = self.nodes.borrow();
        let node = |of: &gtk::DropDown| nodes.get(of.selected() as usize).cloned().unwrap_or_default();
        let (from, to) = (node(&self.from), node(&self.to));
        if from == to {
            return Err(format!("{from} would send that to itself, over no cable"));
        }
        let family = Family::ALL[self.family.selected() as usize];
        Ok((from, Probe::ALL[self.what.selected() as usize].command(&to, family)))
    }

    /// Says what the player shows.
    pub fn show(&self, player: &Player) {
        let playing = player.is_playing();
        self.toggle.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
        self.toggle.set_tooltip_text(Some(if playing { "Pause (Space)" } else { "Play (Space)" }));
        let (at, all) = player.place();
        self.toggle.set_sensitive(all > 0);
        self.back.set_sensitive(at > 1);
        self.on.set_sensitive(at < all);
        let text = match player.flying() {
            Some(f) => format!("{at}/{all}  {}  {}", f.journey.leg(f.hop), f.journey.title),
            None => "Send something, or use a terminal".to_string(),
        };
        self.says.set_text(&text);
    }

    pub fn wait(&self) {
        self.says.set_text("Starting to look at every cable…");
    }
}

/// Where to send from and to, as numbers: a host to a server, unless someone chose.
fn ends(topology: &Topology, from: Option<&str>) -> (usize, usize) {
    let find = |kind: Kind, not: Option<usize>| {
        let nodes = topology.nodes.values().enumerate();
        nodes.filter(|(i, n)| n.kind == kind && Some(*i) != not).map(|(i, _)| i).next()
    };
    let chosen = from.and_then(|f| topology.nodes.get_index_of(f));
    let from = chosen.or_else(|| find(Kind::Host, None)).unwrap_or(0);
    let last_host = || topology.nodes.values().rposition(|n| n.kind == Kind::Host).filter(|i| *i != from);
    let other = || (0..topology.nodes.len()).rev().find(|i| *i != from);
    let to = find(Kind::Server, Some(from)).or_else(last_host).or_else(other).unwrap_or(from);
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_with_something_worth_watching() {
        let ring: Topology = include_str!("../../examples/ring.toml").parse().unwrap();
        assert_eq!(ends(&ring, None), (0, 4), "pc1 to srv");
        assert_eq!(ends(&ring, Some("r2")), (2, 4));
        assert_eq!(ends(&ring, Some("srv")), (4, 0), "not to itself");
        let demo: Topology = include_str!("../../examples/demo.toml").parse().unwrap();
        assert_eq!(ends(&demo, None), (0, 2), "pc1 to pc2");
    }
}

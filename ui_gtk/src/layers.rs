// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panel beside the drawing while packets are watched: the packet that is shown, layer by
//! layer from the top as books draw them, and below it all packets to go back to one.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;

use libadwaita as adw;
use libadwaita::gtk;
use networking_lab_core::packet::OSI;
use networking_lab_core::{Hop, Journey, connections};

use adw::prelude::*;

use crate::paint::{self, Palette};
use crate::player::Player;

struct Layer {
    row: adw::ExpanderRow,
    number: gtk::DrawingArea,
    fields: RefCell<Vec<gtk::Widget>>,
}

pub struct Layers {
    pub root: gtk::ScrolledWindow,
    title: gtk::Label,
    way: gtk::Label,
    hop: gtk::Label,
    /// From the top: the application first.
    layers: Vec<Layer>,
    connections: adw::PreferencesGroup,
    connected: RefCell<Vec<adw::ActionRow>>,
    list: gtk::ListBox,
    listed: RefCell<Vec<usize>>,
    /// Being filled, which is not someone choosing.
    filling: Rc<Cell<bool>>,
    chosen: Rc<dyn Fn(usize)>,
    pub housekeeping: adw::SwitchRow,
}

/// More rows than this nobody scrolls through, and each costs time to make.
const LISTED: usize = 100;

fn label(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().xalign(0.0).wrap(true).css_classes(classes.to_vec()).build()
}

fn number(osi: u8) -> gtk::DrawingArea {
    let area =
        gtk::DrawingArea::builder().content_width(24).content_height(24).valign(gtk::Align::Center).build();
    area.set_draw_func(move |area, cr, w, h| {
        let used = area.is_sensitive();
        let (x, y) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let colour = if used { paint::layer(osi) } else { Palette::of(true).edge() };
        colour.set(cr);
        cr.arc(x, y, 11.0, 0.0, TAU);
        let _ = cr.fill();
        let text = area.create_pango_layout(Some(&osi.to_string()));
        let (tw, th) = text.pixel_size();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.move_to(x - f64::from(tw) / 2.0, y - f64::from(th) / 2.0);
        pangocairo::functions::show_layout(cr, &text);
    });
    area
}

impl Layers {
    pub fn new(chosen: impl Fn(usize) + 'static) -> Layers {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.set_margin_top(18);
        page.set_margin_bottom(24);
        page.set_margin_start(14);
        page.set_margin_end(14);
        let (title, way, hop) = (label(&["title-2"]), label(&[]), label(&["dim-label", "numeric"]));
        let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
        head.append(&title);
        head.append(&way);
        head.append(&hop);
        page.append(&head);

        let stack = adw::PreferencesGroup::builder().title("OSI Layers").build();
        let layers = (1..=7u8).rev().map(|osi| {
            let row =
                adw::ExpanderRow::builder().use_markup(false).title(OSI[usize::from(osi) - 1].0).build();
            row.set_subtitle_lines(3);
            let number = number(osi);
            row.add_prefix(&number);
            stack.add(&row);
            Layer { row, number, fields: RefCell::default() }
        });
        let layers = layers.collect();
        page.append(&stack);

        let connections = adw::PreferencesGroup::builder().title("Connections").visible(false).build();
        connections.set_description(Some("What belongs together. Choose one to see how it begins"));
        page.append(&connections);

        let packets = adw::PreferencesGroup::builder().title("Packets").build();
        packets.set_description(Some("In the order they set out. Choose one to see it again"));
        let list = gtk::ListBox::builder().css_classes(["boxed-list"]).build();
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let housekeeping = adw::SwitchRow::builder()
            .title("Housekeeping")
            .subtitle("Also what nobody asked for, such as routers greeting each other")
            .build();
        packets.add(&housekeeping);
        page.append(&packets);
        page.append(&list);
        let root =
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&page).build();
        let filling: Rc<Cell<bool>> = Rc::default();
        let quiet = filling.clone();
        let chosen = Rc::new(chosen);
        let choose = chosen.clone();
        list.connect_row_activated(move |_, row| {
            if !quiet.get()
                && let Ok(journey) = row.widget_name().parse()
            {
                choose(journey);
            }
        });
        Layers {
            root,
            title,
            way,
            hop,
            layers,
            connections,
            connected: RefCell::default(),
            chosen,
            list,
            listed: RefCell::default(),
            filling,
            housekeeping,
        }
    }

    pub fn show(&self, player: &Player) {
        self.fill_list(player);
        self.fill_connections(player);
        let Some(f) = player.flying() else {
            self.title.set_text("Packets");
            self.way.set_text("Every packet in the lab is shown here, layer by layer.");
            self.hop.set_text("Send something with the bar below, or type ping or curl in a terminal.");
            for (l, (_, purpose)) in self.layers.iter().zip(OSI.iter().rev()) {
                l.row.set_subtitle(purpose);
                l.empty();
                l.row.set_sensitive(true);
                l.number.queue_draw();
            }
            return;
        };
        let hop = &f.journey.hops[f.hop];
        self.title.set_text(&f.journey.title);
        self.way.set_text(&f.journey.way());
        self.hop.set_text(&about(f.journey, f.hop));
        for (l, osi) in self.layers.iter().zip((1..=7u8).rev()) {
            l.show(osi, hop);
        }
    }

    /// One below the other, which is how the versions of HTTP are compared.
    fn fill_connections(&self, player: &Player) {
        let all = connections(player.journeys());
        let mut rows = self.connected.borrow_mut();
        let keep = all.len().min(rows.len());
        for row in rows.drain(keep..) {
            self.connections.remove(&row);
        }
        for (n, c) in all.iter().enumerate() {
            if n == rows.len() {
                let row = adw::ActionRow::builder().use_markup(false).activatable(true).build();
                let chosen = self.chosen.clone();
                row.connect_activated(move |row| {
                    if let Ok(journey) = row.widget_name().parse() {
                        chosen(journey);
                    }
                });
                self.connections.add(&row);
                rows.push(row);
            }
            rows[n].set_title(&c.title());
            rows[n].set_subtitle(&c.summary());
            rows[n].set_widget_name(&c.first.to_string());
        }
        self.connections.set_visible(!all.is_empty());
    }

    fn fill_list(&self, player: &Player) {
        let journeys: Vec<(usize, &Journey)> = player.journeys().rev().take(LISTED).collect();
        self.filling.set(true);
        let mut listed = self.listed.borrow_mut();
        let now: Vec<usize> = journeys.iter().rev().map(|(n, _)| *n).collect();
        // Packets join at the end. Anything else, and it is made anew.
        if !now.starts_with(&listed) {
            self.list.remove_all();
            listed.clear();
        }
        for (n, j) in journeys.iter().rev().skip(listed.len()) {
            let row = adw::ActionRow::builder().use_markup(false).title(&j.title).subtitle(j.way()).build();
            row.set_activatable(true);
            row.set_widget_name(&n.to_string());
            row.set_title_lines(1);
            row.set_subtitle_lines(1);
            self.list.append(&row);
        }
        *listed = now;
        let at = player.current().and_then(|c| listed.iter().position(|n| *n == c));
        self.list.select_row(at.and_then(|at| self.list.row_at_index(at as i32)).as_ref());
        self.filling.set(false);
    }
}

impl Layer {
    fn empty(&self) {
        self.fields.borrow_mut().drain(..).for_each(|f| self.row.remove(&f));
    }

    fn show(&self, osi: u8, hop: &Hop) {
        self.empty();
        let mut lines = Vec::new();
        let add = |name: &str, value: &str, was: Option<&str>| {
            let row = adw::ActionRow::builder().use_markup(false).title(name).subtitle(value).build();
            row.add_css_class("property");
            row.set_subtitle_selectable(true);
            if let Some(was) = was {
                let long = was.len() > 17;
                let was =
                    gtk::Label::builder().label(format!("was {was}")).css_classes(["accent", "caption"]);
                row.add_suffix(&was.wrap(long).max_width_chars(17).xalign(1.0).build());
            }
            self.row.add_row(&row);
            self.fields.borrow_mut().push(row.upcast());
        };
        let mut changed = false;
        if osi == 1 {
            lines.push(format!("{}, {} bytes", hop.link, hop.length));
            add("Cable", &hop.link, None);
            add("Length", &format!("{} bytes", hop.length), None);
            add("Really", "a pair of virtual network cards in this computer", None);
        }
        for l in hop.packet.layer(osi) {
            lines.push(format!("{}: {}", l.protocol, l.summary));
            add("Protocol", &l.protocol, l.added.then_some("not there"));
            changed |= l.added;
            for f in &l.fields {
                changed |= f.was.is_some();
                add(f.name, &f.value, f.was.as_deref());
            }
        }
        let used = !lines.is_empty();
        let name = OSI[usize::from(osi) - 1].0;
        self.row.set_title(&if changed { format!("{name} (changed)") } else { name.to_string() });
        self.row.set_subtitle(&match (used, osi) {
            (true, _) => lines.join("\n"),
            (false, 5 | 6) => "Not a layer of its own here. Programs see to it".to_string(),
            (false, _) => "Nothing in this packet".to_string(),
        });
        self.row.set_sensitive(used);
        self.number.queue_draw();
    }
}

/// Where the packet is, and when. The real times, not those of the playback.
fn about(journey: &Journey, nth: usize) -> String {
    let hop = &journey.hops[nth];
    let after = hop.at - journey.hops[0].at;
    let when = if nth == 0 { String::new() } else { format!(", {after} µs later") };
    let lost = match () {
        _ if hop.is_lost() => ". Nobody got it",
        _ if hop.to.is_empty() => ". The switch did not know the way and asked everyone",
        _ => "",
    };
    format!("Cable {} of {}: {}{when}{lost}", nth + 1, journey.hops.len(), journey.leg(nth))
}

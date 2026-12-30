// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panel beside the drawing: a node, a link, or the whole lab.
//!
//! It is made anew when what it shows has changed, and left alone otherwise, so that nothing
//! typed is lost because a container started.

use std::net::IpAddr;
use std::rc::Rc;

use ipnet::IpNet;
use libadwaita as adw;
use libadwaita::gtk::{self, gio};
use networking_lab_core::{
    Command, Edit, Family, Kind, Level, LinkChange, LinkKind, Node, NodeChange, PlanNode, Route, Routing,
    Via, default_image, topology,
};

use adw::prelude::*;

use crate::file_editor;
use crate::menu::{self, Verb};
use crate::scene::{Scene, Target};
use crate::window::Ui;

/// Everything the panel shows. If this is the same, so is the panel.
pub fn key(scene: &Scene, selected: Option<&Target>) -> String {
    let t = &scene.topology;
    format!("{selected:?}{:?}{:?}{:?}{:?}{:?}", t.name, t.images, t.nodes, t.links, scene.plan)
}

/// The panel, and the line in it that says what the engine says.
pub fn build(ui: &Rc<Ui>, scene: &Scene, selected: Option<&Target>) -> (gtk::ScrolledWindow, gtk::Label) {
    let status = gtk::Label::builder().xalign(0.0).css_classes(["dim-label"]).wrap(true).build();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
    page.set_margin_top(18);
    page.set_margin_bottom(24);
    page.set_margin_start(14);
    page.set_margin_end(14);
    let title = match selected {
        Some(Target::Node(n) | Target::Link(n)) => n.clone(),
        None => scene.topology.name.clone(),
    };
    let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let title = gtk::Label::builder().label(title).xalign(0.0).css_classes(["title-2"]).wrap(true).build();
    head.append(&title);
    head.append(&status);
    page.append(&head);
    match selected {
        Some(Target::Node(n)) => node(ui, scene, n, &page),
        Some(Target::Link(l)) => link(ui, scene, l, &page),
        None => lab(ui, scene, &page),
    }
    let scroll =
        gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&page).build();
    (scroll, status)
}

fn children(of: &gtk::Widget) -> Vec<gtk::Widget> {
    std::iter::successors(of.first_child(), |c| c.next_sibling()).collect()
}

/// The way to what has the keyboard, counted from the end at each step: what grows in a panel is a
/// list, and the field that adds to it is its last row.
pub fn place_of_focus(panel: &gtk::Widget) -> Option<Vec<usize>> {
    let mut at = panel.root()?.focus()?;
    let mut place = Vec::new();
    while at != *panel {
        place.push(std::iter::successors(at.next_sibling(), |c| c.next_sibling()).count());
        at = at.parent()?;
    }
    place.reverse();
    Some(place)
}

pub fn focus_at(panel: &gtk::Widget, place: &[usize]) {
    let mut at = panel.clone();
    for from_end in place {
        let mut inside = children(&at);
        if inside.is_empty() {
            break;
        }
        at = inside.swap_remove(inside.len().saturating_sub(from_end + 1));
    }
    if !at.grab_focus() {
        at.child_focus(gtk::DirectionType::TabForward);
    }
}

fn group(page: &gtk::Box, title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    page.append(&group);
    group
}

fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    // Names and addresses are not markup.
    let row = adw::ActionRow::builder().use_markup(false).title(title).subtitle(subtitle).build();
    row.set_subtitle_selectable(true);
    row
}

/// A row that leads to something else in the drawing.
fn leads_to(ui: &Rc<Ui>, row: &adw::ActionRow, target: Target) {
    row.set_subtitle_selectable(false);
    row.set_activatable(true);
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let ui = ui.clone();
    row.connect_activated(move |_| ui.select(Some(target.clone())));
}

fn entry(title: &str, text: &str, apply: impl Fn(&str) + 'static) -> adw::EntryRow {
    let row = adw::EntryRow::builder().title(title).text(text).show_apply_button(true).build();
    row.connect_apply(move |r| apply(r.text().trim()));
    row
}

fn switch(title: &str, subtitle: &str, on: bool, change: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(on).build();
    row.connect_active_notify(move |r| change(r.is_active()));
    row
}

fn button(label: &str, verb: Verb, classes: &[&str]) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .action_name(format!("win.{}", verb.id()))
        .css_classes(classes.to_vec())
        .hexpand(true)
        .build()
}

fn node(ui: &Rc<Ui>, scene: &Scene, name: &str, page: &gtk::Box) {
    let Some(spec) = scene.topology.nodes.get(name) else { return };
    let set = |change: NodeChange| Edit::SetNode { node: name.to_string(), change };

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let terminal = button("Terminal", Verb::Lab(Command::Exec), &["pill"]);
    let more = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text("More")
        .menu_model(&sections(&menu::NODE))
        .css_classes(["circular"])
        .valign(gtk::Align::Center)
        .build();
    actions.append(&terminal);
    actions.append(&more);
    page.append(&actions);

    let general = group(page, "");
    let (u, from) = (ui.clone(), name.to_string());
    let rename = entry("Name", name, move |to| {
        if to != from {
            let edit = Edit::RenameNode { node: from.clone(), to: to.to_string() };
            if u.edit(vec![edit]) {
                u.select(Some(Target::Node(to.to_string())));
            }
        }
    });
    ui.name_entry.replace(Some(rename.clone()));
    general.add(&rename);

    let kind = adw::ComboRow::builder()
        .title("Kind")
        .model(&gtk::StringList::new(&Kind::ALL.map(Kind::title)))
        .selected(Kind::ALL.iter().position(|k| *k == spec.kind).unwrap_or(0) as u32)
        .build();
    let (u, edits) = (ui.clone(), Kind::ALL.map(|k| set(NodeChange::Kind(k))));
    kind.connect_selected_notify(move |r| {
        u.edit(vec![edits[r.selected() as usize].clone()]);
    });
    general.add(&kind);
    if spec.kind == Kind::Router {
        let (u, on, off) =
            (ui.clone(), set(NodeChange::Routing(Routing::Ospf)), set(NodeChange::Routing(Routing::Static)));
        general.add(&switch("OSPF", "Find routes together", spec.routing == Routing::Ospf, move |is| {
            u.edit(vec![if is { on.clone() } else { off.clone() }]);
        }));
    }
    for family in Family::ALL {
        let others: Vec<Family> = spec.families.iter().copied().filter(|f| *f != family).collect();
        let both: Vec<Family> =
            Family::ALL.into_iter().filter(|f| others.contains(f) || *f == family).collect();
        let (u, with, without) =
            (ui.clone(), set(NodeChange::Families(both)), set(NodeChange::Families(others.clone())));
        let row = switch(&family.to_string(), "", spec.speaks(family), move |is| {
            u.edit(vec![if is { with.clone() } else { without.clone() }]);
        });
        // A node speaks at least one.
        row.set_sensitive(!(spec.speaks(family) && others.is_empty()));
        general.add(&row);
    }

    if let Some(plan) = scene.plan.node(name) {
        if !plan.interfaces.is_empty() {
            let interfaces = group(page, "Interfaces");
            for i in &plan.interfaces {
                let addresses: Vec<_> = i.addresses.iter().map(|a| a.to_string()).collect();
                let row = row(&format!("{} on {}", i.name, i.link), &addresses.join("\n"));
                leads_to(ui, &row, Target::Link(i.link.clone()));
                interfaces.add(&row);
            }
        }
        routes(ui, spec, plan, page);
        files(ui, spec, plan, page);
    }

    let more = group(page, "Container");
    let usual = scene.topology.images.get(&spec.kind).cloned();
    let usual = usual.unwrap_or_else(|| default_image(spec.kind).to_string());
    let (u, name) = (ui.clone(), name.to_string());
    let now = spec.image.clone().unwrap_or_else(|| usual.clone());
    more.add(&entry("Image", &now, move |to| {
        let image = (!to.is_empty() && to != usual).then(|| to.to_string());
        u.edit(vec![Edit::SetNode { node: name.clone(), change: NodeChange::Image(image) }]);
    }));
}

fn route_row(route: &str) -> adw::ActionRow {
    let (to, via) = route.split_once(" via ").unwrap_or((route, ""));
    row(to, &format!("via {via}"))
}

fn small_button(icon: &str, tip: &str, does: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    button.connect_clicked(move |_| does());
    button
}

fn routes(ui: &Rc<Ui>, spec: &Node, plan: &PlanNode, page: &gtk::Box) {
    let node = plan.name.clone();
    let set = move |change: NodeChange| vec![Edit::SetNode { node: node.clone(), change }];
    let routes = group(page, "Routes");
    if spec.kind != Kind::Router {
        routes.set_description(Some("Leave the gateway empty to have one found"));
    }

    let written = |r: &&networking_lab_core::PlanRoute| spec.routes.iter().any(|w| w.dest == r.dest);
    let found: Vec<_> = plan.routes.iter().filter(|r| !written(r)).collect();
    let gateways: Vec<_> = found
        .iter()
        .filter_map(|r| match r.via {
            Via::Address(a) => Some(a.to_string()),
            Via::Outside(_) => None,
        })
        .collect();
    let (u, edit) = (ui.clone(), set.clone());
    routes.add(&entry("Default gateway", &gateways.join(", "), move |text| match addresses(text) {
        Ok(gateways) => {
            u.edit(edit(NodeChange::Gateways(gateways)));
        }
        Err(e) => u.toast(&e),
    }));
    for r in found.iter().filter(|r| matches!(r.via, Via::Outside(_))) {
        routes.add(&route_row(&r.to_string()));
    }
    for (i, r) in spec.routes.iter().enumerate() {
        let row = route_row(&r.to_string());
        let mut rest = spec.routes.clone();
        rest.remove(i);
        let (u, edits) = (ui.clone(), set(NodeChange::Routes(rest)));
        row.add_suffix(&small_button("list-remove-symbolic", "Remove This Route", move || {
            u.edit(edits.clone());
        }));
        routes.add(&row);
    }
    let (u, all) = (ui.clone(), spec.routes.clone());
    let add = entry("Add a route", "", move |text| match text.parse::<Route>() {
        Ok(route) => {
            u.edit(set(NodeChange::Routes(all.iter().copied().chain([route]).collect())));
        }
        Err(e) => u.toast(&e),
    });
    add.set_tooltip_text(Some("Like 10.0.3.0/24 via 10.0.2.2, or 2001:db8:3::/64 via 2001:db8:2::2"));
    routes.add(&add);
}

fn files(ui: &Rc<Ui>, spec: &Node, plan: &PlanNode, page: &gtk::Box) {
    let node = plan.name.clone();
    let files = group(page, "Files");
    let (u, n) = (ui.clone(), node.clone());
    let add = small_button("list-add-symbolic", "Place a File in the Node", move || {
        file_editor::open(&u, &n, None);
    });
    files.set_header_suffix(Some(&add));
    if plan.files.is_empty() {
        files.set_description(Some("Placed in the node before it starts"));
    }
    for (path, content) in &plan.files {
        let own = spec.files.contains_key(path);
        let row = row(path, if own { "Yours" } else { "Generated. Change it to make it yours" });
        row.set_subtitle_selectable(false);
        row.set_activatable(true);
        let (u, n, p, c) = (ui.clone(), node.clone(), path.clone(), content.clone());
        row.connect_activated(move |_| file_editor::open(&u, &n, Some((&p, &c))));
        if own {
            let change = NodeChange::File { path: path.clone(), content: None };
            let (u, edit) = (ui.clone(), Edit::SetNode { node: node.clone(), change });
            row.add_suffix(&small_button("list-remove-symbolic", "Remove This File", move || {
                u.edit(vec![edit.clone()]);
            }));
        }
        row.add_suffix(&gtk::Image::from_icon_name("document-edit-symbolic"));
        files.add(&row);
    }
}

fn link(ui: &Rc<Ui>, scene: &Scene, name: &str, page: &gtk::Box) {
    let Some(link) = scene.link(name) else { return };
    let set = |change: LinkChange| Edit::SetLink { link: name.to_string(), change };

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for verb in menu::LINK.concat() {
        actions.append(&button(verb.label(), verb, &["pill"]));
    }
    page.append(&actions);

    let general = group(page, "");
    let subnets: Vec<_> = link.subnets.iter().map(|s| s.to_string()).collect();
    let (u, l) = (ui.clone(), name.to_string());
    general.add(&entry("Subnets", &subnets.join(", "), move |text| {
        let read: Result<Vec<IpNet>, String> = words(text).map(topology::subnet).collect();
        match read {
            Ok(s) => {
                u.edit(vec![Edit::SetLink { link: l.clone(), change: LinkChange::Subnets(s) }]);
            }
            Err(e) => u.toast(&e),
        }
    }));
    let (u, on, off) = (ui.clone(), set(LinkChange::External(true)), set(LinkChange::External(false)));
    let outside = "Reaches the internet and your own network";
    general.add(&switch("Connected to the outside", outside, link.external, move |is| {
        u.edit(vec![if is { on.clone() } else { off.clone() }]);
    }));

    let members = group(page, "Connected");
    members.set_description(Some("Leave an address empty to have one picked"));
    for m in &link.members {
        let interface = scene.plan.node(&m.node).and_then(|n| n.interface_on(name));
        let now: Vec<_> = interface.iter().flat_map(|i| &i.addresses).map(|a| a.addr().to_string()).collect();
        let (u, l, n) = (ui.clone(), name.to_string(), m.node.clone());
        let row = entry(&m.node, &now.join(", "), move |text| match addresses(text) {
            Ok(addresses) => {
                let change = LinkChange::Addresses { node: n.clone(), addresses };
                u.edit(vec![Edit::SetLink { link: l.clone(), change }]);
            }
            Err(e) => u.toast(&e),
        });
        let (u, edit) = (ui.clone(), Edit::Detach { link: name.to_string(), node: m.node.clone() });
        row.add_suffix(&small_button(
            "list-remove-symbolic",
            &format!("Take {} Off This Link", m.node),
            move || {
                u.edit(vec![edit.clone()]);
            },
        ));
        members.add(&row);
    }

    let remove =
        gtk::Button::builder().label("Remove Link").css_classes(["pill", "destructive-action"]).build();
    let u = ui.clone();
    remove.connect_clicked(move |_| u.remove_selected());
    page.append(&remove);
}

fn addresses(text: &str) -> Result<Vec<IpAddr>, String> {
    words(text).map(|w| w.parse().map_err(|_| format!("{w} is not an address"))).collect()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ' ']).filter(|w| !w.is_empty())
}

fn lab(ui: &Rc<Ui>, scene: &Scene, page: &gtk::Box) {
    if !scene.plan.diagnostics.is_empty() {
        let problems = group(page, "Problems");
        for d in &scene.plan.diagnostics {
            let error = d.level == Level::Error;
            let row = row(&d.message, "");
            row.set_title_lines(0);
            let icon = gtk::Image::from_icon_name(if error {
                "dialog-error-symbolic"
            } else {
                "dialog-warning-symbolic"
            });
            icon.add_css_class(if error { "error" } else { "warning" });
            row.add_prefix(&icon);
            problems.add(&row);
        }
    }
    let (u, now) = (ui.clone(), scene.topology.name.clone());
    let name = entry("Name", &now.clone(), move |to| {
        if to != now {
            u.edit(vec![Edit::RenameLab { to: to.to_string() }]);
        }
    });
    group(page, "").add(&name);
    ui.lab_name.replace(Some(name));
    if !scene.topology.nodes.is_empty() {
        let nodes = group(page, "Nodes");
        for (name, node) in &scene.topology.nodes {
            let addresses = scene.plan.node(name).map(|p| {
                let all = Family::ALL.into_iter().filter_map(|f| p.address(f));
                all.map(|a| a.to_string()).collect::<Vec<_>>().join("\n")
            });
            let row = row(name, &addresses.unwrap_or_default());
            row.add_prefix(&gtk::Image::from_icon_name(icon(node.kind)));
            leads_to(ui, &row, Target::Node(name.clone()));
            nodes.add(&row);
        }
    }
    if !scene.topology.links.is_empty() {
        let links = group(page, "Links");
        for link in &scene.topology.links {
            let what = match link.kind {
                _ if link.external => "Outside",
                LinkKind::Cable => "Cable",
                LinkKind::Segment => "Switch",
            };
            let row = row(&link.name, what);
            leads_to(ui, &row, Target::Link(link.name.clone()));
            links.add(&row);
        }
    }
}

pub fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Host => "computer-symbolic",
        Kind::Router => "network-transmit-receive-symbolic",
        Kind::Server => "network-server-symbolic",
    }
}

/// A menu from data.
pub fn sections(verbs: &[&[Verb]]) -> gio::Menu {
    let menu = gio::Menu::new();
    for section in verbs {
        let part = gio::Menu::new();
        for v in *section {
            part.append(Some(v.label()), Some(&format!("win.{}", v.id())));
        }
        menu.append_section(None, &part);
    }
    menu
}

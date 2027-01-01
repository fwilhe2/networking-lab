// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The window. What is in the document is asked of [`App`], what runs is asked of the engine,
//! and what is kept here is only how it is being looked at.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use libadwaita as adw;
use libadwaita::gtk::{self, gdk, gio, glib};
use networking_lab_core::{
    App, Command, Edit, Frame, Kind, Level, Observer, Position, Topology, Traffic, edit, layout,
};
use networking_lab_engine::{
    self as engine, Mend, Reach, Seen, closed, drift, leftovers, render, settles, unplugged,
};

use adw::prelude::*;

use crate::drawer::{self, Drawer};
use crate::inspector;
use crate::lab::{News, Runner, away};
use crate::layers::Layers;
use crate::menu::{self, CanvasKey, Own, Place, Verb};
use crate::packet_bar::{Does, PacketBar};
use crate::paint::{self, Cable, Look, Palette, Word};
use crate::path_bar::PathBar;
use crate::player::{Flying, Player};
use crate::scene::{Camera, Guides, Scene, Target};

pub const APP_ID: &str = "io.github.fwilhe2.NetworkingLab";

const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// Further than a hand shakes during a click, in pixels.
const DRAG: f64 = 6.0;
/// How long Check waits for routing protocols to settle.
const PATIENCE: Duration = Duration::from_secs(45);
/// How often a path that is shown is looked at again. A router answers this often without
/// holding back.
const AGAIN: Duration = Duration::from_secs(3);
/// How long frames are gathered, so that a packet has arrived before it is shown to leave.
const GATHER: Duration = Duration::from_millis(300);
/// The key of the panel with the layers of a packet.
const LAYERS: &str = "layers";

const EXAMPLES: [(&str, &str); 6] = [
    ("Two hosts and a router", include_str!("../../examples/demo.toml")),
    ("Routers that find their own routes", include_str!("../../examples/ospf.toml")),
    ("Two ways to the same server", include_str!("../../examples/ring.toml")),
    ("A way out to the internet", include_str!("../../examples/internet.toml")),
    ("IPv4-only and IPv6-only hosts", include_str!("../../examples/old-and-new.toml")),
    ("IPv4 across an IPv6-only core", include_str!("../../examples/ipv6-core.toml")),
];

/// Carries the core's notifications to the main loop. Several in a row are one redraw.
struct Notifier(async_channel::Sender<()>);

impl Observer for Notifier {
    fn changed(&self) {
        let _ = self.0.send_blocking(());
    }
}

/// What the pressed pointer is doing.
enum Drag {
    Node { name: String, from: Position, moved: bool },
    Pan { last: (f64, f64), moved: bool },
    Cable,
}

pub struct Ui {
    app: Arc<App>,
    runner: Runner,

    pub window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    toasts: adw::ToastOverlay,
    banner: adw::Banner,
    split: adw::OverlaySplitView,
    overlay: gtk::Overlay,
    area: gtk::DrawingArea,
    empty: adw::StatusPage,
    primary: gtk::Button,
    primary_content: adw::ButtonContent,
    side: adw::Bin,
    side_key: RefCell<String>,
    side_about: RefCell<Option<Target>>,
    side_status: RefCell<gtk::Label>,
    pub name_entry: RefCell<Option<adw::EntryRow>>,
    pub lab_name: RefCell<Option<adw::EntryRow>>,
    now: gtk::Label,
    spinner: gtk::Spinner,
    drawer: Rc<Drawer>,
    toast: RefCell<Option<adw::Toast>>,
    /// The document an Undo in the toast is about. Undoing another would be a surprise.
    toast_about: RefCell<Option<String>>,

    scene: RefCell<Scene>,
    camera: Cell<Camera>,
    /// Until someone moves the view, it keeps showing everything.
    fitting: Cell<bool>,
    selected: RefCell<Option<Target>>,
    hover: RefCell<Option<Target>>,
    pointer: Cell<(f64, f64)>,
    drag: RefCell<Option<Drag>>,
    cable: RefCell<Option<Cable>>,
    /// The cable follows the pointer with no button held, after a click on a dot.
    loose: Cell<bool>,
    guides: Cell<Guides>,
    landed: RefCell<Option<(String, f64)>>,
    animation: RefCell<Option<adw::TimedAnimation>>,

    /// What the engine last answered. None before it has.
    seen: RefCell<Option<Seen>>,
    words: RefCell<HashMap<String, Word>>,
    reach: RefCell<Vec<Reach>>,
    unplugged: RefCell<BTreeSet<(String, String)>>,
    /// The ends the spanning tree protocol keeps closed.
    closed: RefCell<BTreeSet<(String, String)>>,
    path_bar: PathBar,
    paths: RefCell<Vec<engine::Path>>,
    /// Counts the questions about a path, so that a late answer to an old one is dropped.
    path_asked: Cell<u64>,
    packet_bar: PacketBar,
    layers: Layers,
    player: RefCell<Player>,
    capture: RefCell<Option<engine::Capture>>,
    /// The nodes that ran when the capture began.
    captured: RefCell<BTreeSet<String>>,
    /// Counts the captures, so that a late one is dropped.
    watched: Cell<u64>,
    ticking: Cell<bool>,
    busy: RefCell<Option<&'static str>>,
    /// Someone is asking the engine now, and whether to ask again after.
    looking: Cell<bool>,
    look_again: Cell<bool>,
    /// How often in a row it looked and saw nothing new.
    in_vain: Cell<u32>,

    file: RefCell<Option<PathBuf>>,
    /// What the file held when it was last read or written.
    disk: RefCell<Option<String>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    closing: Cell<bool>,
}

type Work = Pin<Box<dyn Future<Output = Result<(), String>>>>;

impl Ui {
    // ---- the document ----------------------------------------------------------------------

    /// Applies edits as one undo step. False if the core refused, which is shown.
    pub fn edit(&self, edits: Vec<Edit>) -> bool {
        let draws = edits.iter().any(|e| !matches!(e, Edit::SetNode { .. } | Edit::SetLink { .. }));
        let mut all = if draws { layout::pin(&self.app.topology()) } else { Vec::new() };
        all.extend(edits);
        match self.app.apply_all(&all) {
            Ok(()) => true,
            Err(e) => {
                self.toast(&e.to_string());
                // Whatever was typed or switched goes back to what the document says.
                self.side_key.borrow_mut().clear();
                self.app_changed();
                false
            }
        }
    }

    pub fn toast(&self, message: &str) {
        self.show_toast(adw::Toast::builder().title(message).use_markup(false).build());
    }

    fn show_toast(&self, toast: adw::Toast) {
        self.toast_about.replace(None);
        if let Some(old) = self.toast.replace(Some(toast.clone())) {
            old.dismiss();
        }
        self.toasts.add_toast(toast);
    }

    /// Reads the document back after it changed.
    fn app_changed(&self) {
        let scene = Scene::new(&self.app);
        if self.toast_about.borrow().as_ref().is_some_and(|t| *t != self.app.text()) {
            self.toast_about.replace(None);
            if let Some(old) = self.toast.take() {
                old.dismiss();
            }
        }
        if !self.selected.borrow().as_ref().is_none_or(|s| scene.has(s)) {
            self.selected.replace(None);
        }
        self.hover.replace(None);
        if !self.path_bar.fits(&scene.topology) {
            self.end_path();
        }
        if !self.packet_bar.fits(&scene.topology) {
            self.end_packets();
        }
        *self.scene.borrow_mut() = scene;
        self.refresh();
    }

    /// Brings every widget in line with what is known.
    fn refresh(&self) {
        let scene = self.scene.borrow();
        let selected = self.selected.borrow().clone();
        let seen = self.seen.borrow();
        let busy = *self.busy.borrow();
        let engine = self.runner.engine();
        let there = seen.as_ref().is_some_and(|s| !s.is_empty());
        let nodes = scene.topology.nodes.len();

        let dirty = if self.app.is_dirty() { "• " } else { "" };
        self.title.set_title(&format!("{dirty}{}", scene.topology.name));
        self.window.set_title(Some(&format!("{} — Networking Lab", scene.topology.name)));
        let running = seen.as_ref().map_or(0, |s| s.nodes.iter().filter(|n| n.is_running()).count());
        self.title.set_subtitle(&match (&engine, busy) {
            (Err(_), _) => "No container engine".to_string(),
            (_, Some(busy)) => busy.to_string(),
            (Ok(e), _) if !there => format!("Not running · {}", e.name()),
            (Ok(e), _) if running == nodes => format!("Running on {}", e.name()),
            (Ok(e), _) => format!("{running} of {nodes} running on {}", e.name()),
        });

        let errors: Vec<_> = scene.plan.diagnostics.iter().filter(|d| d.level == Level::Error).collect();
        let cannot = match &engine {
            Err(e) => Some(e.clone()),
            _ if nodes == 0 => Some("Draw a network first".to_string()),
            _ => errors.first().map(|d| d.message.clone()),
        };
        let idle = busy.is_none();
        let node_selected = matches!(selected, Some(Target::Node(_)));
        let made = match &selected {
            Some(Target::Node(n)) => seen.as_ref().and_then(|s| s.node(n)),
            _ => None,
        };
        let out = self.unplugged.borrow();
        // Whether each cable of the selected link is in, at the nodes that run.
        let plugs: Vec<bool> = match &selected {
            Some(Target::Link(l)) => {
                let runs = |n: &str| seen.as_ref().and_then(|s| s.node(n)).is_some_and(|n| n.is_running());
                let ends = scene.link(l).into_iter().flat_map(|l| &l.members).filter(|m| runs(&m.node));
                ends.map(|m| !out.contains(&(l.clone(), m.node.clone()))).collect()
            }
            _ => Vec::new(),
        };
        for (command, enabled) in [
            (Command::Undo, self.app.can_undo()),
            (Command::Redo, self.app.can_redo()),
            (Command::Up, cannot.is_none() && idle),
            (Command::Down, there && idle),
            (Command::Check, cannot.is_none() && there && idle),
            (Command::Render, errors.is_empty() && nodes > 0),
            (Command::Build, engine.is_ok() && idle),
            (Command::Rename, node_selected),
            (Command::Remove, node_selected),
            (Command::Files, node_selected && errors.is_empty()),
            (Command::Exec, made.is_some_and(|n| n.is_running())),
            (Command::Path, made.is_some_and(|n| n.is_running()) && nodes > 1 && errors.is_empty()),
            (Command::Packets, running > 0 && errors.is_empty()),
            (Command::Unplug, idle && plugs.contains(&true)),
            (Command::Plug, idle && plugs.contains(&false)),
            (Command::Logs, made.is_some()),
            (Command::Inspect, made.is_some()),
        ] {
            self.enable(Verb::Lab(command), enabled);
        }

        let stop = there && idle;
        self.primary.set_action_name(Some(if stop { "win.down" } else { "win.up" }));
        self.primary_content.set_label(if stop { "Stop" } else { "Start" });
        self.primary_content.set_icon_name(if stop {
            "media-playback-stop-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
        if stop {
            self.primary.remove_css_class("suggested-action");
        } else {
            self.primary.add_css_class("suggested-action");
        }
        self.primary.set_tooltip_text(Some(&match (&cannot, stop) {
            (_, true) => "Remove the lab's containers and networks (Ctrl+Shift+R)".to_string(),
            (Some(why), _) => why.clone(),
            (None, _) => "Start the lab (Ctrl+R)".to_string(),
        }));

        let differs = seen.as_ref().filter(|_| there && idle && errors.is_empty());
        // A pulled cable was pulled by someone, and the drawing shows it.
        let differs =
            differs.map_or(0, |s| drift(&scene.plan, s).iter().filter(|d| d.mend != Mend::Plug).count());
        if let Some(first) = errors.first() {
            self.banner.set_title(&first.message);
            self.banner.set_button_label((errors.len() > 1).then_some("Show All"));
        } else if differs > 0 {
            self.banner.set_title("The running lab differs from the drawing");
            self.banner.set_button_label(Some("Show…"));
        }
        self.banner.set_revealed(!errors.is_empty() || differs > 0);

        if let Some(row) = &*self.lab_name.borrow() {
            // Its containers carry the name. Renamed, they would be left behind.
            row.set_sensitive(!there && idle);
            row.set_title(if there { "Name (stop the lab to change it)" } else { "Name" });
        }
        self.empty.set_visible(nodes == 0);
        self.spinner.set_visible(!idle);
        self.spinner.set_spinning(!idle);
        let word = |n: &str| self.words.borrow().get(n).map(|w| w.text.clone());
        self.side_status.borrow().set_text(&match &selected {
            Some(Target::Node(n)) => word(n).unwrap_or_else(|| "Not running".into()),
            Some(Target::Link(l)) => {
                let network = seen.as_ref().is_some_and(|s| s.networks.iter().any(|n| n.link == *l));
                match plugs.iter().filter(|p| !**p).count() {
                    _ if !network => "Not running".into(),
                    0 => "Network is there".into(),
                    n if n == plugs.len() => "Unplugged".into(),
                    _ => "Partly unplugged".into(),
                }
            }
            None => match nodes {
                0 => "Nothing drawn yet".into(),
                1 => "1 node".into(),
                n => format!("{n} nodes, {} links", scene.topology.links.len()),
            },
        });
        self.area.queue_draw();
    }

    fn enable(&self, verb: Verb, enabled: bool) {
        if let Some(action) = self.window.lookup_action(verb.id()).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(enabled);
        }
    }

    /// Makes the panel anew if what it shows has changed.
    fn rebuild_side(self: &Rc<Self>) {
        let selected = self.selected.borrow().clone();
        let scene = self.scene.borrow();
        if selected.is_none() && self.packet_bar.is_open() {
            if self.side_key.replace(LAYERS.into()) != LAYERS {
                self.side.set_child(Some(&self.layers.root));
                self.layers.show(&self.player.borrow());
            }
            return;
        }
        let key = inspector::key(&scene, selected.as_ref());
        if *self.side_key.borrow() == key {
            return;
        }
        self.name_entry.replace(None);
        self.lab_name.replace(None);
        let (panel, status) = inspector::build(self, &scene, selected.as_ref());
        // The same thing after an edit stays where it was being read, and typed in.
        let before = self.side.child().and_downcast::<gtk::ScrolledWindow>();
        let same = *self.side_about.borrow() == selected && *self.side_key.borrow() != LAYERS;
        let before = before.filter(|_| same);
        let typed_in = before.as_ref().and_then(|b| inspector::place_of_focus(b.upcast_ref()));
        if let Some(at) = before.map(|b| b.vadjustment().value()).filter(|at| *at > 0.0) {
            let left = Cell::new(Some(at));
            panel.vadjustment().connect_changed(move |a| {
                if a.upper() > a.page_size()
                    && let Some(at) = left.take()
                {
                    // Not now: it is being laid out, and would show the top all the same.
                    let a = a.clone();
                    glib::idle_add_local_once(move || a.set_value(at));
                }
            });
        }
        self.side_about.replace(selected.clone());
        self.side.set_child(Some(&panel));
        if let Some(place) = typed_in {
            inspector::focus_at(panel.upcast_ref(), &place);
        }
        self.side_status.replace(status);
        self.side_key.replace(key);
    }

    fn changed(self: &Rc<Self>) {
        self.app_changed();
        self.rebuild_side();
        self.refresh();
    }

    pub fn select(self: &Rc<Self>, target: Option<Target>) {
        if *self.selected.borrow() != target {
            self.selected.replace(target);
            self.rebuild_side();
            self.refresh();
        }
    }

    // ---- drawing ---------------------------------------------------------------------------

    fn size(&self) -> (f64, f64) {
        (f64::from(self.area.width()), f64::from(self.area.height()))
    }

    fn world(&self, x: f64, y: f64) -> Position {
        self.camera.get().world(self.size(), x, y)
    }

    fn draw(&self, cr: &gtk::cairo::Context) {
        let words = self.words.borrow();
        let selected = self.selected.borrow();
        let hover = self.hover.borrow();
        let cable = self.cable.borrow();
        let landed = self.landed.borrow();
        let reach = self.reach.borrow();
        let paths = self.paths.borrow();
        let unplugged = self.unplugged.borrow();
        let closed = self.closed.borrow();
        let player = self.player.borrow();
        // Without motion a packet is on its cable, and then on the next.
        let still = !adw::is_animations_enabled(&self.area);
        let packet = player.flying().map(|f| if still { Flying { progress: 0.5, ..f } } else { f });
        let look = Look {
            selected: selected.as_ref(),
            hover: hover.as_ref(),
            cable: cable.as_ref(),
            guides: self.guides.get(),
            words: Some(&words),
            reach: &reach,
            paths: &paths,
            packet,
            unplugged: Some(&unplugged),
            closed: Some(&closed),
            landed: landed.as_ref().map(|(n, t)| (n.as_str(), *t)),
            focused: self.area.has_focus(),
        };
        let dark = adw::StyleManager::default().is_dark();
        paint::paint(cr, self.size(), &self.camera.get(), &self.scene.borrow(), &look, &Palette::of(dark));
    }

    /// Runs `step` from 0 to 1. At once, if the system wants no motion.
    fn animate(self: &Rc<Self>, ms: u32, easing: adw::Easing, step: impl Fn(&Rc<Ui>, f64) + 'static) {
        if let Some(old) = self.animation.take() {
            old.skip();
        }
        let ui = self.clone();
        let target = adw::CallbackAnimationTarget::new(move |t| {
            step(&ui, t);
            ui.area.queue_draw();
        });
        let animation = adw::TimedAnimation::new(&self.area, 0.0, 1.0, ms, target);
        animation.set_easing(easing);
        animation.play();
        self.animation.replace(Some(animation));
    }

    /// The view that shows everything, clear of the bar for packets.
    fn fitted(&self) -> Camera {
        let ((width, height), covered) = (self.size(), self.packet_bar.covers());
        let mut camera = Camera::fit((width, height - covered), self.scene.borrow().bounds());
        camera.pan(0.0, -covered / 2.0);
        camera
    }

    fn fit_now(&self) {
        self.camera.set(self.fitted());
    }

    fn fit(self: &Rc<Self>) {
        self.fitting.set(true);
        let (from, to) = (self.camera.get(), self.fitted());
        self.animate(250, adw::Easing::EaseOutCubic, move |ui, t| ui.camera.set(from.between(to, t)));
    }

    fn zoom(&self, factor: f64, (x, y): (f64, f64)) {
        self.fitting.set(false);
        let mut camera = self.camera.get();
        camera.zoom_at(self.size(), x, y, camera.zoom * factor);
        self.camera.set(camera);
        self.area.queue_draw();
    }

    fn pan(&self, dx: f64, dy: f64) {
        self.fitting.set(false);
        let mut camera = self.camera.get();
        camera.pan(dx, dy);
        self.camera.set(camera);
        self.area.queue_draw();
    }

    // ---- editing by hand -------------------------------------------------------------------

    /// Adds a node, plugged into `from` if there is one, and shows it landing.
    fn add(self: &Rc<Self>, kind: Kind, place: Option<Position>, from: Option<String>) {
        let t = self.app.topology();
        let name = layout::free_name(&t, kind);
        let taken: Vec<Position> = {
            let scene = self.scene.borrow();
            scene.places.values().chain(&scene.hubs).copied().collect()
        };
        let place = place.map(layout::snap).unwrap_or_else(|| {
            // To the right of what is selected, so that a row can be typed.
            let beside = match &*self.selected.borrow() {
                Some(Target::Node(n)) => self.scene.borrow().places.get(n).copied(),
                _ => None,
            };
            let near = beside.map(|p| Position { x: p.x + layout::SPACING.x, y: p.y });
            layout::free_spot(&taken, near.unwrap_or(self.camera.get().middle))
        });
        let mut edits =
            vec![Edit::AddNode { node: name.clone(), kind }, Edit::Move { node: name.clone(), to: place }];
        edits.extend(from.map(|f| connect(vec![f, name.clone()], false)));
        if !self.edit(edits) {
            return;
        }
        self.selected.replace(Some(Target::Node(name.clone())));
        self.changed();
        self.area.grab_focus();
        let size = self.size();
        let (x, y) = self.camera.get().screen(size, place);
        let from = self.camera.get();
        let hidden = x < 60.0 || y < 110.0 || x > size.0 - 60.0 || y > size.1 - 70.0;
        let to = if hidden { self.fitted() } else { from };
        self.animate(320, adw::Easing::EaseOutBack, move |ui, t| {
            if hidden {
                ui.camera.set(from.between(to, t));
            }
            let done = t == 1.0;
            ui.landed.replace((!done).then(|| (name.clone(), 0.3 + 0.7 * t)));
        });
    }

    pub fn remove_selected(self: &Rc<Self>) {
        let Some(target) = self.selected.borrow().clone() else { return };
        let (edit, name) = match target {
            Target::Node(node) => (Edit::RemoveNode { node: node.clone() }, node),
            Target::Link(link) => (Edit::RemoveLink { link: link.clone() }, link),
        };
        if self.edit(vec![edit]) {
            self.selected.replace(None);
            self.changed();
            let toast = adw::Toast::builder().title(format!("Removed {name}")).use_markup(false);
            self.show_toast(toast.button_label("Undo").action_name("win.undo").build());
            self.toast_about.replace(Some(self.app.text()));
        }
    }

    /// Starts pulling a cable. The core says what it could be plugged into.
    fn pull(&self, from: &str, to: Position) {
        let text = self.app.text();
        let t = self.app.topology();
        let nodes = t.nodes.keys().filter(|n| *n != from).map(|n| Target::Node(n.clone()));
        let all = nodes.chain(t.links.iter().map(|l| Target::Link(l.name.clone())));
        let possible = all.filter(|target| edit::apply(&text, &plug(from, target)).is_ok()).collect();
        self.cable.replace(Some(Cable { from: from.to_string(), to, landing: None, possible }));
        self.area.queue_draw();
    }

    fn pull_to(&self, x: f64, y: f64) {
        let p = self.world(x, y);
        let under = self.scene.borrow().target_at(p);
        if let Some(cable) = &mut *self.cable.borrow_mut() {
            cable.to = p;
            cable.landing = under.filter(|t| cable.possible.contains(t));
        }
        self.area.queue_draw();
    }

    fn drop_cable(&self) {
        self.loose.set(false);
        self.cable.replace(None);
        self.area.queue_draw();
    }

    /// Lets go of the cable: plugs it in, or asks what should be at its end.
    fn plug_in(self: &Rc<Self>, x: f64, y: f64) {
        self.pull_to(x, y);
        let Some(cable) = self.cable.borrow().clone() else { return };
        self.loose.set(false);
        if let Some(target) = &cable.landing {
            self.drop_cable();
            self.edit(vec![plug(&cable.from, target)]);
            return;
        }
        // Onto itself or something it cannot be plugged into.
        if self.scene.borrow().target_at(cable.to).is_some() {
            return self.drop_cable();
        }
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let popover = gtk::Popover::builder()
            .child(&choices)
            .pointing_to(&gdk::Rectangle::new(x as i32, y as i32, 1, 1))
            .build();
        popover.set_parent(&self.overlay);
        let nodes = Kind::ALL.map(|k| (k.title(), inspector::icon(k), Some(k)));
        for (label, icon, kind) in nodes.into_iter().chain([("Outside", "weather-few-clouds-symbolic", None)])
        {
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.append(&gtk::Image::from_icon_name(icon));
            content.append(&gtk::Label::new(Some(label)));
            let b = gtk::Button::builder().child(&content).css_classes(["flat"]).width_request(76).build();
            let (ui, popover, cable) = (self.clone(), popover.clone(), cable.clone());
            b.connect_clicked(move |_| {
                popover.popdown();
                match kind {
                    Some(kind) => ui.add(kind, Some(cable.to), Some(cable.from.clone())),
                    None => {
                        ui.edit(vec![connect(vec![cable.from.clone()], true)]);
                    }
                }
            });
            choices.append(&b);
        }
        let ui = self.clone();
        popover.connect_closed(move |p| {
            ui.drop_cable();
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    // ---- the lab ---------------------------------------------------------------------------

    fn spawn(self: &Rc<Self>, work: impl Future<Output = ()> + 'static) {
        glib::spawn_future_local(work);
    }

    /// Asks the engine what is there. Asked again meanwhile, it asks once more after.
    fn look(self: &Rc<Self>) {
        if self.looking.replace(true) {
            self.look_again.set(true);
            return;
        }
        let ui = self.clone();
        self.spawn(async move {
            loop {
                ui.look_again.set(false);
                let name = ui.app.topology().name;
                ui.runner.follow(&name).await;
                let seen = ui.runner.ask(&name, |l| l.observe()).await.ok();
                if ui.look_again.get() {
                    continue;
                }
                let words = seen.iter().flat_map(|s| &s.nodes).map(|n| {
                    let running = n.is_running();
                    let text = match running {
                        true => n.status.clone(),
                        false if n.exit_code != 0 => format!("{} ({})", n.status, n.exit_code),
                        false => n.status.clone(),
                    };
                    (n.name.clone(), Word { text, running })
                });
                ui.words.replace(words.collect());
                ui.unplugged.replace(seen.iter().flat_map(|s| unplugged(&ui.app.plan(), s)).collect());
                ui.closed.replace(seen.iter().flat_map(|s| closed(&ui.app.plan(), s)).collect());
                let new = *ui.seen.borrow() != seen;
                ui.in_vain.set(if new { 0 } else { ui.in_vain.get() + 1 });
                if ui.in_vain.get() < 30 && seen.as_ref().is_some_and(|s| settles(&ui.app.plan(), s)) {
                    // The engine says nothing when a switch opens a port or a node gets its
                    // address, so it is asked. Not for ever: perhaps nobody hands them out.
                    let ui = Rc::downgrade(&ui);
                    glib::timeout_add_seconds_local_once(1, move || {
                        ui.upgrade().inspect(|ui| ui.look());
                    });
                }
                if seen.as_ref().is_none_or(|s| s.is_empty()) {
                    ui.end_path();
                    ui.end_packets();
                    ui.rebuild_side();
                }
                if ui.seen.replace(seen.clone()) != seen {
                    // What answered before may not now.
                    ui.reach.replace(Vec::new());
                }
                ui.looking.set(false);
                ui.refresh();
                ui.capture_again();
                break;
            }
        });
    }

    /// Does something slow to the lab, one thing at a time, and says so meanwhile.
    fn work(self: &Rc<Self>, doing: &'static str, failed: &'static str, work: Work) {
        if self.busy.borrow().is_some() {
            return;
        }
        self.busy.replace(Some(doing));
        self.refresh();
        let ui = self.clone();
        self.spawn(async move {
            let result = work.await;
            ui.busy.replace(None);
            ui.look();
            ui.refresh();
            if let Err(e) = result {
                let dialog = adw::AlertDialog::new(Some(failed), Some(&e));
                dialog.add_response("close", "_Close");
                dialog.present(Some(&ui.window));
            }
        });
    }

    fn start(self: &Rc<Self>) {
        let (ui, plan) = (self.clone(), self.app.plan());
        let up = async move { ui.runner.ask(&plan.lab.clone(), move |l| l.up(&plan)).await };
        self.work("Starting…", "The Lab Did Not Start", Box::pin(up));
    }

    fn start_over(self: &Rc<Self>) {
        let (ui, plan) = (self.clone(), self.app.plan());
        let up = async move { ui.runner.ask(&plan.lab.clone(), move |l| l.recreate(&plan, &[])).await };
        self.work("Starting over…", "The Lab Did Not Start", Box::pin(up));
    }

    fn prune(self: &Rc<Self>) {
        let (ui, plan) = (self.clone(), self.app.plan());
        let prune = async move { ui.runner.ask(&plan.lab.clone(), move |l| l.prune(&plan, &[])).await };
        self.work("Removing leftovers…", "The Leftovers Were Not Removed", Box::pin(prune));
    }

    async fn stop(self: Rc<Self>) {
        let name = self.app.topology().name;
        let body = "Its containers and networks are removed, with everything changed inside them. The drawing stays.";
        let dialog = adw::AlertDialog::new(Some(&format!("Stop {name}?")), Some(body));
        dialog.add_responses(&[("cancel", "_Cancel"), ("stop", "_Stop")]);
        dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("stop"));
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(&self.window)).await == "stop" {
            let ui = self.clone();
            let down = async move { ui.runner.ask(&name, |l| l.down()).await };
            self.work("Stopping…", "The Lab Did Not Stop", Box::pin(down));
        }
    }

    /// What differs between the drawing and the lab, and what can be done about it.
    async fn differences(self: Rc<Self>) {
        let Some(seen) = self.seen.borrow().clone() else { return };
        let list: Vec<_> =
            drift(&self.app.plan(), &seen).iter().map(|d| format!("{}: {}", d.what, d.message)).collect();
        let body = format!(
            "{}\n\nStarting what is missing leaves running nodes as they are. Removing leftovers takes away what is no \
             longer in the drawing and not in use. Starting over makes the whole lab \
             again from the drawing, and loses what was changed inside it.",
            list.join("\n")
        );
        let dialog = adw::AlertDialog::new(Some("The Lab Differs From the Drawing"), Some(&body));
        dialog.add_responses(&[
            ("cancel", "_Cancel"),
            ("over", "Start _Over"),
            ("prune", "Remove _Leftovers"),
            ("up", "Start _Missing"),
        ]);
        dialog.set_response_appearance("prune", adw::ResponseAppearance::Destructive);
        dialog.set_response_enabled("prune", !leftovers(&self.app.plan(), &seen, &[]).is_empty());
        dialog.set_response_appearance("over", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("up", adw::ResponseAppearance::Suggested);
        let runs = |n: &str| seen.node(n).is_some_and(|n| n.is_running());
        dialog.set_response_enabled("up", self.app.plan().nodes.iter().any(|n| !runs(&n.name)));
        dialog.set_close_response("cancel");
        match dialog.choose_future(Some(&self.window)).await.as_str() {
            "over" => self.start_over(),
            "prune" => self.prune(),
            "up" => self.start(),
            _ => {}
        }
    }

    fn check(self: &Rc<Self>) {
        let (ui, plan) = (self.clone(), self.app.plan());
        let check = async move {
            let reach = ui.runner.ask(&plan.lab.clone(), move |l| l.check(&plan, PATIENCE)).await?;
            let silent = reach.iter().filter(|r| !r.ok).count();
            let from = reach.iter().find(|r| !r.ok).or(reach.first()).map(|r| r.from.clone());
            if !matches!(&*ui.selected.borrow(), Some(Target::Node(_))) || silent > 0 {
                // Something to look at: whoever gets no answer.
                ui.selected.replace(from.map(Target::Node));
            }
            ui.rebuild_side();
            ui.toast(&match (reach.len(), silent) {
                (0, _) => "There is nothing to ping".to_string(),
                (_, 0) => "Every node answers every other".to_string(),
                (all, n) => format!("{n} of {all} pings had no answer"),
            });
            ui.reach.replace(reach);
            Ok(())
        };
        self.work("Pinging…", "The Lab Could Not Be Checked", Box::pin(check));
    }

    /// Pulls the cables of the selected link, or puts them back.
    fn set_plugs(self: &Rc<Self>, on: bool) {
        let Some(Target::Link(link)) = self.selected.borrow().clone() else { return };
        let (ui, plan) = (self.clone(), self.app.plan());
        let work = async move {
            let change = move |l: &engine::Lab| match on {
                true => l.plug(&plan, &link, None),
                false => l.unplug(&plan, &link, None),
            };
            ui.runner.ask(&ui.app.topology().name, change).await
        };
        match on {
            true => self.work("Plugging in…", "The Cable Was Not Plugged In", Box::pin(work)),
            false => self.work("Unplugging…", "The Cable Was Not Unplugged", Box::pin(work)),
        }
    }

    /// Opens the bar for a path from the selected node. The next node clicked is where it goes.
    fn begin_path(self: &Rc<Self>) {
        let Some(Target::Node(from)) = self.selected.borrow().clone() else { return };
        self.end_packets();
        self.rebuild_side();
        let nodes: Vec<String> = self.scene.borrow().topology.nodes.keys().cloned().collect();
        self.path_bar.open(&nodes, &from);
        self.show_path();
    }

    fn end_path(&self) {
        self.path_asked.set(self.path_asked.get() + 1);
        self.paths.replace(Vec::new());
        self.path_bar.root.set_visible(false);
        self.area.queue_draw();
    }

    /// Asks for the path the bar names, and again as long as it is shown: a network finds other
    /// ways, and that is the point of looking.
    fn show_path(self: &Rc<Self>) {
        let asked = self.path_asked.get() + 1;
        self.path_asked.set(asked);
        self.paths.replace(Vec::new());
        self.area.queue_draw();
        let Some((from, to)) = self.path_bar.ends() else { return };
        self.path_bar.wait();
        let ui = self.clone();
        self.spawn(async move {
            let mut before = None;
            while ui.path_asked.get() == asked {
                if !ui.window.is_suspended() {
                    let (plan, from, to) = (ui.app.plan(), from.clone(), to.clone());
                    let lab = plan.lab.clone();
                    let look = move |l: &engine::Lab| l.path(&plan, &from, &to);
                    let answer = match before {
                        None => ui.runner.ask(&lab, look).await,
                        // Not logged, or the log would hold little else.
                        Some(_) => ui.runner.ask_quietly(&lab, look).await,
                    };
                    if ui.path_asked.get() != asked {
                        return;
                    }
                    ui.path_bar.show(&answer);
                    let paths = answer.unwrap_or_default();
                    let way: Vec<_> = paths.iter().map(|p| (p.nodes().join(" "), p.reason.clone())).collect();
                    // Something happened, perhaps in a terminal: a cable pulled, a node stopped.
                    if before.replace(way.clone()).is_some_and(|b| b != way) {
                        ui.look();
                    }
                    ui.paths.replace(paths);
                    ui.area.queue_draw();
                }
                glib::timeout_future(AGAIN).await;
            }
        });
    }

    /// Opens the bar and the panel for packets, or closes them.
    fn toggle_packets(self: &Rc<Self>) {
        if self.packet_bar.is_open() {
            self.end_packets();
        } else {
            self.end_path();
            let from = match &*self.selected.borrow() {
                Some(Target::Node(n)) => Some(n.clone()),
                _ => None,
            };
            self.packet_bar.open(&self.scene.borrow().topology, from.as_deref());
            self.selected.replace(None);
            if !self.split.is_collapsed() {
                self.split.set_show_sidebar(true);
            }
            self.capture();
        }
        if self.fitting.get() {
            self.fit();
        }
        self.rebuild_side();
        self.refresh();
    }

    fn end_packets(&self) {
        self.watched.set(self.watched.get() + 1);
        self.drop_capture();
        self.player.borrow_mut().clear();
        self.packet_bar.root.set_visible(false);
        self.area.queue_draw();
    }

    fn drop_capture(&self) {
        if let Some(capture) = self.capture.take() {
            // It waits for processes to end.
            gio::spawn_blocking(move || drop(capture));
        }
    }

    fn running(&self) -> BTreeSet<String> {
        let words = self.words.borrow();
        words.iter().filter(|(_, w)| w.running).map(|(n, _)| n.clone()).collect()
    }

    /// Nodes that were started, or made again, are not looked into yet.
    fn capture_again(self: &Rc<Self>) {
        let broken = self.capture.borrow_mut().as_mut().is_some_and(|c| c.is_broken());
        let changed = self.capture.borrow().is_some() && *self.captured.borrow() != self.running();
        if self.packet_bar.is_open() && self.busy.borrow().is_none() && (broken || changed) {
            self.capture();
        }
    }

    /// Looks at every cable until the bar closes, and hands what it sees to the player.
    fn capture(self: &Rc<Self>) {
        let session = self.watched.get() + 1;
        self.watched.set(session);
        self.drop_capture();
        self.captured.replace(self.running());
        self.packet_bar.send.set_sensitive(false);
        self.packet_bar.wait();
        let (ui, plan) = (self.clone(), self.app.plan());
        let (tell, heard) = async_channel::unbounded::<Frame>();
        self.spawn(async move {
            let of = plan.clone();
            let start = move |l: &engine::Lab| {
                l.packets(&of, move |f| {
                    let _ = tell.send_blocking(f);
                })
            };
            let capture = ui.runner.ask(&plan.lab, start).await;
            if ui.watched.get() != session {
                gio::spawn_blocking(move || drop(capture));
                return;
            }
            match capture {
                Ok(capture) => {
                    ui.capture.replace(Some(capture));
                }
                Err(e) => {
                    ui.toast(&e);
                    ui.end_packets();
                    return ui.rebuild_side();
                }
            }
            ui.packet_bar.send.set_sensitive(true);
            ui.show_packet();
            let mut traffic = Traffic::default();
            while let Ok(first) = heard.recv().await {
                traffic.add(first);
                glib::timeout_future(GATHER).await;
                while let Ok(frame) = heard.try_recv() {
                    traffic.add(frame);
                }
                let (all, of) = (traffic.clone(), plan.clone());
                let outside = move |link: &str| of.networks.iter().any(|n| n.name == link && n.external);
                let journeys = away(move || all.journeys(outside)).await;
                if ui.watched.get() != session {
                    return;
                }
                ui.player.borrow_mut().set(journeys.unwrap_or_default());
                ui.show_packet();
                ui.play();
                if traffic.is_full() {
                    ui.toast(&format!("Stopped looking after {} frames", traffic.len()));
                    return ui.drop_capture();
                }
            }
        });
    }

    /// Brings the bar, the panel and the drawing in line with the player.
    fn show_packet(&self) {
        let player = self.player.borrow();
        self.packet_bar.show(&player);
        if *self.side_key.borrow() == LAYERS {
            self.layers.show(&player);
        }
        self.area.queue_draw();
    }

    /// Lets the player run, for as long as it has something to show.
    fn play(self: &Rc<Self>) {
        if !self.player.borrow().moves() || self.ticking.replace(true) {
            return;
        }
        let (ui, last) = (self.clone(), Cell::new(None));
        self.area.add_tick_callback(move |area, clock| {
            let now = clock.frame_time();
            // After a pause of the window it goes on where it was.
            let seconds = last.replace(Some(now)).map_or(0.0, |l| (now - l) as f64 / 1e6).min(0.1);
            let another = ui.player.borrow_mut().tick(seconds);
            if another {
                ui.show_packet();
            }
            area.queue_draw();
            if ui.player.borrow().moves() {
                return glib::ControlFlow::Continue;
            }
            ui.ticking.set(false);
            ui.show_packet();
            glib::ControlFlow::Break
        });
    }

    fn packets_do(self: &Rc<Self>, does: Does) {
        match does {
            Does::Send => return self.send(),
            Does::Close => return self.toggle_packets(),
            Does::Speed(speed) => self.player.borrow_mut().speed = speed,
            Does::Back => self.player.borrow_mut().go(-1),
            Does::On => self.player.borrow_mut().go(1),
            Does::Toggle => self.player.borrow_mut().toggle(),
        }
        if !matches!(does, Does::Speed(_)) {
            // The packet, not the node that was looked at.
            self.select(None);
        }
        self.show_packet();
        self.play();
    }

    /// Runs what the bar says in its node. The packets come by themselves.
    fn send(self: &Rc<Self>) {
        let (node, command) = match self.packet_bar.wants() {
            Ok(wants) => wants,
            Err(e) => return self.toast(&e),
        };
        self.select(None);
        self.player.borrow_mut().catch_up();
        self.show_packet();
        let (ui, lab) = (self.clone(), self.app.topology().name);
        self.spawn(async move {
            let said = command.join(" ");
            let argv = ui.runner.ask(&lab, move |l| l.exec_command(&node, &command, false)).await;
            let argv = match argv {
                Ok(argv) => argv,
                Err(e) => return ui.toast(&e),
            };
            let line = argv.join(" ");
            ui.now.set_text(&line);
            ui.drawer.print(&format!("$ {line}\n"));
            let run = move || std::process::Command::new(&argv[0]).args(&argv[1..]).output();
            let Ok(Ok(out)) = away(run).await else { return ui.toast(&format!("{said} did not run")) };
            let text = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
            ui.drawer.print(&text);
            if !out.status.success() {
                let why = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no answer");
                ui.toast(&format!("{said}: {why}"));
            }
        });
    }

    /// Runs a verb on the selected node.
    async fn on_node(self: Rc<Self>, verb: Command) -> Result<(), String> {
        let Some(Target::Node(node)) = self.selected.borrow().clone() else { return Ok(()) };
        let plan = self.app.plan();
        let n = node.clone();
        match verb {
            Command::Exec => {
                let about = drawer::About { kind: drawer::Kind::Terminal, lab: plan.lab.clone(), node };
                if !self.drawer.back_to(&about) {
                    let argv = self.runner.ask(&plan.lab, move |l| l.exec_command(&n, &[], true)).await?;
                    self.drawer.open(about, &argv);
                }
            }
            Command::Inspect => {
                let raw = self.runner.ask(&plan.lab, move |l| l.inspect_node(&n)).await?;
                let text = serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())?;
                self.show_text(&format!("What the Engine Knows About {node}"), &text);
            }
            Command::Logs => {
                let about = drawer::About { kind: drawer::Kind::Logs, lab: plan.lab.clone(), node };
                if !self.drawer.back_to(&about) {
                    let argv = self.runner.ask(&plan.lab, move |l| l.logs_command(&n, true)).await?;
                    self.drawer.open(about, &argv);
                }
            }
            Command::Files => {
                let files = plan.node(&node).map(|n| n.files.clone()).unwrap_or_default();
                let all: Vec<_> = files.iter().map(|(p, c)| format!("# {p}\n{}\n", c.trim_end())).collect();
                let none = "No file is placed in it. A router with OSPF gets its configuration this way.";
                let text = if all.is_empty() { none.to_string() } else { all.join("\n") };
                self.show_text(&format!("Files Placed in {node}"), &text);
            }
            _ => unreachable!("{} is not about a node that runs", verb.id()),
        }
        Ok(())
    }

    fn show_text(&self, title: &str, text: &str) {
        let view = gtk::TextView::builder()
            .editable(false)
            .monospace(true)
            .top_margin(12)
            .bottom_margin(12)
            .left_margin(12)
            .right_margin(12)
            .build();
        view.buffer().set_text(text);
        let copy = gtk::Button::builder().icon_name("edit-copy-symbolic").tooltip_text("Copy All").build();
        let all = text.to_string();
        copy.connect_clicked(move |b| b.clipboard().set_text(&all));
        let header = adw::HeaderBar::new();
        header.pack_start(&copy);
        let page = adw::ToolbarView::new();
        page.add_top_bar(&header);
        page.set_content(Some(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).build()));
        let dialog = adw::Dialog::builder().title(title).content_width(760).content_height(560);
        dialog.child(&page).build().present(Some(&self.window));
    }

    fn show_commands(&self) {
        let (program, flavor) = match self.runner.engine() {
            Ok(e) => (e.name(), e.flavor()),
            Err(_) => ("podman".to_string(), networking_lab_engine::Flavor::Podman),
        };
        let made = render(&self.app.plan(), flavor);
        if made.is_ok() {
            self.show_text("Commands That Start This Lab", &made.script(&program));
        } else {
            let why: Vec<_> = made.diagnostics.iter().map(|d| d.message.clone()).collect();
            self.toast(&why.join("; "));
        }
    }

    fn heard(self: &Rc<Self>, news: News) {
        match news {
            News::Runs(command) => self.now.set_text(&format!("$ {command}")),
            News::Ran(r) => {
                self.drawer.print(&format!("$ {}\n", r.command));
                if r.exit != Some(0) {
                    let how = r.exit.map_or("timed out".to_string(), |e| format!("exit status {e}"));
                    self.drawer.print(&format!("{}\n{how}\n", r.stderr.trim_end()));
                }
                // A new container is worth showing before the last one is there.
                if [" start ", " rm ", " ip link set "].iter().any(|w| r.command.contains(w)) {
                    self.look();
                }
            }
            News::Moved => self.look(),
        }
    }

    // ---- files -----------------------------------------------------------------------------

    fn read(self: &Rc<Self>, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        self.app.open(&text).map_err(|e| e.to_string())?;
        self.opened(Some(path.to_path_buf()), Some(text));
        Ok(())
    }

    /// Another document is open now.
    fn opened(self: &Rc<Self>, file: Option<PathBuf>, disk: Option<String>) {
        self.selected.replace(None);
        self.drop_cable();
        self.words.replace(HashMap::new());
        self.reach.replace(Vec::new());
        self.unplugged.replace(BTreeSet::new());
        self.closed.replace(BTreeSet::new());
        self.end_path();
        self.seen.replace(None);
        self.set_file(file, disk);
        self.changed();
        self.fit_now();
        self.fitting.set(true);
        self.look();
    }

    fn set_file(self: &Rc<Self>, file: Option<PathBuf>, disk: Option<String>) {
        let monitor = file.as_ref().and_then(|f| {
            let flags = gio::FileMonitorFlags::WATCH_MOVES;
            gio::File::for_path(f).monitor_file(flags, gio::Cancellable::NONE).ok()
        });
        if let Some(m) = &monitor {
            let ui = self.clone();
            m.connect_changed(move |_, _, _, _| ui.disk_changed());
        }
        self.file.replace(file);
        self.disk.replace(disk);
        self.monitor.replace(monitor);
    }

    /// Someone edited the file by hand, which is as good a way as any.
    fn disk_changed(self: &Rc<Self>) {
        let Some(path) = self.file.borrow().clone() else { return };
        let Ok(text) = std::fs::read_to_string(path) else { return };
        if self.disk.borrow().as_ref() == Some(&text) || self.app.is_dirty() {
            // With unsaved changes here, saving asks which to keep.
            return;
        }
        // Half a file while it is being written is no topology, and the rest follows.
        if self.app.open(&text).is_ok() {
            self.disk.replace(Some(text));
            self.toast("The file changed, and was read again");
        }
    }

    async fn save(self: &Rc<Self>) -> bool {
        let Some(path) = self.file.borrow().clone() else { return self.save_as().await };
        let there = std::fs::read_to_string(&path).ok();
        if there.is_some() && there != *self.disk.borrow() {
            let body = "It was changed by something else since it was opened here. Saving replaces that.";
            let dialog = adw::AlertDialog::new(Some("Replace the File?"), Some(body));
            dialog.add_responses(&[("cancel", "_Cancel"), ("replace", "_Replace")]);
            dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
            dialog.set_close_response("cancel");
            if dialog.choose_future(Some(&self.window)).await != "replace" {
                return false;
            }
        }
        self.write(&path)
    }

    fn write(self: &Rc<Self>, path: &Path) -> bool {
        let text = self.app.text();
        let file = gio::File::for_path(path);
        let flags = gio::FileCreateFlags::NONE;
        match file.replace_contents(text.as_bytes(), None, false, flags, gio::Cancellable::NONE) {
            Ok(_) => {
                self.set_file(Some(path.to_path_buf()), Some(text));
                self.app.mark_saved();
                true
            }
            Err(e) => {
                self.toast(&format!("Not saved: {}", e.message()));
                false
            }
        }
    }

    async fn save_as(self: &Rc<Self>) -> bool {
        let name = format!("{}.toml", self.app.topology().name);
        let dialog = gtk::FileDialog::builder().title("Save As").initial_name(name).build();
        match dialog.save_future(Some(&self.window)).await.ok().and_then(|f| f.path()) {
            Some(path) => self.write(&path),
            None => false,
        }
    }

    async fn open(self: Rc<Self>) {
        if !self.may_discard().await {
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Topologies"));
        filter.add_suffix("toml");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder().title("Open").filters(&filters).build();
        if let Ok(file) = dialog.open_future(Some(&self.window)).await
            && let Some(path) = file.path()
            && let Err(e) = self.read(&path)
        {
            self.toast(&e);
        }
    }

    async fn new_lab(self: Rc<Self>) {
        if !self.may_discard().await {
            return;
        }
        let name = gtk::Entry::builder().text("lab").activates_default(true).build();
        let dialog =
            adw::AlertDialog::new(Some("New Lab"), Some("Its containers and networks start with this name."));
        dialog.set_extra_child(Some(&name));
        dialog.add_responses(&[("cancel", "_Cancel"), ("create", "C_reate")]);
        dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("create"));
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(&self.window)).await == "create" {
            match self.app.create(name.text().trim()) {
                Ok(()) => self.opened(None, None),
                Err(e) => self.toast(&e.to_string()),
            }
        }
    }

    fn open_example(self: &Rc<Self>, text: &'static str) {
        let ui = self.clone();
        self.spawn(async move {
            if ui.may_discard().await && ui.app.open(text).is_ok() {
                ui.opened(None, None);
            }
        });
    }

    /// True when what is open may go.
    async fn may_discard(self: &Rc<Self>) -> bool {
        if !self.app.is_dirty() {
            return true;
        }
        let dialog = adw::AlertDialog::new(
            Some("Save Changes?"),
            Some("Changes that are not saved are lost. A lab that runs keeps running."),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("discard", "_Discard"), ("save", "_Save")]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        match dialog.choose_future(Some(&self.window)).await.as_str() {
            "discard" => true,
            "save" => self.save().await,
            _ => false,
        }
    }

    // ---- verbs -----------------------------------------------------------------------------

    fn run(self: &Rc<Self>, verb: Verb) {
        let ui = self.clone();
        match verb {
            Verb::Lab(command) => self.run_command(command),
            Verb::Own(own) => match own {
                Own::Open => self.spawn(ui.open()),
                Own::Save => self.spawn(async move {
                    ui.save().await;
                }),
                Own::SaveAs => self.spawn(async move {
                    ui.save_as().await;
                }),
                Own::Fit => self.fit(),
                Own::ZoomIn => self.zoom(1.25, (self.size().0 / 2.0, self.size().1 / 2.0)),
                Own::ZoomOut => self.zoom(0.8, (self.size().0 / 2.0, self.size().1 / 2.0)),
                Own::Inspector => self.split.set_show_sidebar(!self.split.shows_sidebar()),
                Own::Shortcuts => self.shortcuts(),
                Own::About => self.about(),
                Own::Close => self.window.close(),
            },
        }
    }

    fn run_command(self: &Rc<Self>, command: Command) {
        let ui = self.clone();
        match command {
            Command::New => self.spawn(ui.new_lab()),
            Command::Undo => {
                self.app.undo();
            }
            Command::Redo => {
                self.app.redo();
            }
            Command::Plan => {
                self.select(None);
                self.split.set_show_sidebar(true);
            }
            Command::Render => self.show_commands(),
            Command::Up => self.start(),
            Command::Down => self.spawn(ui.stop()),
            Command::Check => self.check(),
            Command::Log => self.drawer.toggle_commands(),
            Command::Build => {
                let build = async move {
                    let build = |l: &networking_lab_engine::Lab| {
                        let mut images = Kind::ALL.map(networking_lab_core::default_image).to_vec();
                        images.sort_unstable();
                        images.dedup();
                        images.into_iter().try_for_each(|i| l.build(i))
                    };
                    ui.runner.ask("", build).await
                };
                self.work("Building images…", "The Images Were Not Built", Box::pin(build));
            }
            Command::Exec | Command::Inspect | Command::Logs | Command::Files => self.spawn(async move {
                if let Err(e) = ui.clone().on_node(command).await {
                    ui.toast(&e);
                }
            }),
            Command::Path => self.begin_path(),
            Command::Packets => self.toggle_packets(),
            Command::Unplug => self.set_plugs(false),
            Command::Plug => self.set_plugs(true),
            Command::Rename => {
                self.split.set_show_sidebar(true);
                if let Some(entry) = &*self.name_entry.borrow() {
                    entry.grab_focus();
                }
            }
            Command::Remove => self.remove_selected(),
            // These have no action, because `menu::place` says they are done directly.
            _ => debug_assert!(matches!(menu::place(command), Place::Direct(_)), "{}", command.id()),
        }
    }

    fn shortcuts(&self) {
        let page = adw::PreferencesPage::new();
        let keys = adw::PreferencesGroup::builder().title("Keys").build();
        for verb in Verb::all().into_iter().filter(|v| !v.accels().is_empty()) {
            let label = gtk::accelerator_parse(verb.accels()[0]);
            let label = label.map(|(key, mods)| gtk::accelerator_get_label(key, mods)).unwrap_or_default();
            let row = adw::ActionRow::builder().title(verb.label()).build();
            row.add_suffix(&gtk::Label::builder().label(label).css_classes(["dim-label"]).build());
            keys.add(&row);
        }
        let hands = adw::PreferencesGroup::builder().title("By Hand").build();
        for command in Command::ALL {
            if let Place::Direct(how) = menu::place(*command) {
                hands.add(&adw::ActionRow::builder().title(command.label()).subtitle(how).build());
            }
        }
        page.add(&hands);
        page.add(&keys);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&page));
        let dialog =
            adw::Dialog::builder().title("Keyboard and Pointer").content_width(460).content_height(600);
        dialog.child(&view).build().present(Some(&self.window));
    }

    fn about(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Networking Lab")
            .application_icon(APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("Florian Wilhelm")
            .license_type(gtk::License::Gpl30)
            .comments("Draw a network and run it in containers")
            .website("https://github.com/fwilhe2/networking-lab")
            .issue_url("https://github.com/fwilhe2/networking-lab/issues")
            .build();
        crate::licences::add_to(&about);
        about.present(Some(&self.window));
    }
}

fn connect(nodes: Vec<String>, external: bool) -> Edit {
    Edit::Connect { nodes, name: None, subnets: Vec::new(), external, vlan: None, vlans: Vec::new() }
}

/// What plugging a cable from a node into something means.
fn plug(from: &str, target: &Target) -> Edit {
    match target {
        Target::Node(n) => connect(vec![from.to_string(), n.clone()], false),
        Target::Link(l) => Edit::Attach { link: l.clone(), node: from.to_string(), addresses: Vec::new() },
    }
}

/// Builds the window around a document and shows it.
pub fn build(application: &adw::Application, app: Arc<App>, file: Option<PathBuf>) {
    let action = |v: Verb| format!("win.{}", v.id());
    let icon_button = |icon: &str, verb: Verb, tip: &str| {
        gtk::Button::builder().icon_name(icon).action_name(action(verb)).tooltip_text(tip).build()
    };

    let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).focusable(true).build();
    area.update_property(&[gtk::accessible::Property::Label(
        "The network. The inspector lists every node and link.",
    )]);
    let empty = adw::StatusPage::builder()
        .icon_name("network-workgroup-symbolic")
        .title("Draw a Network")
        .description("Add a host and a router, then pull a cable from one to the other")
        .can_target(true)
        .build();
    let tools = gtk::Box::builder()
        .css_classes(["osd", "toolbar"])
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .margin_top(14)
        .spacing(4)
        .build();
    let overlay = gtk::Overlay::builder().child(&area).build();
    overlay.add_overlay(&empty);
    overlay.add_overlay(&tools);

    let path_bar = PathBar::new();
    overlay.add_overlay(&path_bar.root);
    let packet_bar = PacketBar::new();
    overlay.add_overlay(&packet_bar.root);
    let (choose, chosen) = async_channel::unbounded();
    let layers = Layers::new(move |journey| {
        let _ = choose.try_send(journey);
    });

    let banner = adw::Banner::new("");
    banner.set_use_markup(false);
    let now = gtk::Label::builder()
        .label("The engine's commands appear here as they run")
        .css_classes(["monospace", "caption", "dim-label"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let spinner = gtk::Spinner::builder().visible(false).build();
    let strip = gtk::Box::builder().spacing(8).margin_start(4).margin_end(4).build();
    strip.append(&spinner);
    strip.append(&now);
    strip.append(&gtk::Image::from_icon_name("pan-up-symbolic"));
    let strip = gtk::Button::builder()
        .child(&strip)
        .css_classes(["flat"])
        .action_name(action(Verb::Lab(Command::Log)))
        .tooltip_text("Show All Commands (Ctrl+L)")
        .build();

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&overlay));
    let of = application.clone();
    let drawer = Drawer::new(&toasts, &area, move |typing| set_accels(&of, typing));
    let canvas = adw::ToolbarView::new();
    canvas.add_top_bar(&banner);
    canvas.set_content(Some(&drawer.paned));
    canvas.add_bottom_bar(&strip);
    canvas.set_bottom_bar_style(adw::ToolbarStyle::RaisedBorder);
    let side = adw::Bin::new();
    let split = adw::OverlaySplitView::builder()
        .sidebar_position(gtk::PackType::End)
        .content(&canvas)
        .sidebar(&side)
        .min_sidebar_width(280.0)
        .max_sidebar_width(340.0)
        .build();

    let title = adw::WindowTitle::new("", "");
    let header = adw::HeaderBar::builder().title_widget(&title).build();
    header.pack_start(
        &gtk::Button::builder()
            .label("Open")
            .action_name(action(Verb::Own(Own::Open)))
            .tooltip_text("Open a Topology (Ctrl+O)")
            .build(),
    );
    header.pack_start(&icon_button("edit-undo-symbolic", Verb::Lab(Command::Undo), "Undo (Ctrl+Z)"));
    header.pack_start(&icon_button("edit-redo-symbolic", Verb::Lab(Command::Redo), "Redo (Ctrl+Shift+Z)"));
    let menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("Main Menu")
        .menu_model(&inspector::sections(&menu::PRIMARY))
        .primary(true)
        .build();
    header.pack_end(&icon_button("sidebar-show-right-symbolic", Verb::Own(Own::Inspector), "Inspector (F9)"));
    header.pack_end(&menu);
    let primary_content = adw::ButtonContent::new();
    let primary = gtk::Button::builder().child(&primary_content).build();
    header.pack_end(&primary);

    let page = adw::ToolbarView::new();
    page.add_top_bar(&header);
    page.set_content(Some(&split));
    let window = adw::ApplicationWindow::builder()
        .application(application)
        .default_width(1120)
        .default_height(720)
        .width_request(560)
        .height_request(420)
        .content(&page)
        .build();
    let narrow = adw::BreakpointCondition::parse("max-width: 760sp").expect("a valid condition");
    let narrow = adw::Breakpoint::new(narrow);
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    narrow.add_setter(&split, "show-sidebar", Some(&false.to_value()));
    window.add_breakpoint(narrow);

    let (news, heard) = async_channel::unbounded();
    let disk = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    let ui = Rc::new(Ui {
        scene: RefCell::new(Scene::new(&app)),
        app,
        runner: Runner::new(news),
        window: window.clone(),
        title,
        toasts,
        banner,
        split,
        overlay,
        area,
        empty,
        primary,
        primary_content,
        side,
        side_key: RefCell::default(),
        side_about: RefCell::default(),
        side_status: RefCell::default(),
        name_entry: RefCell::default(),
        lab_name: RefCell::default(),
        now,
        spinner,
        drawer,
        toast: RefCell::default(),
        toast_about: RefCell::default(),
        camera: Cell::default(),
        fitting: Cell::new(true),
        selected: RefCell::default(),
        hover: RefCell::default(),
        pointer: Cell::default(),
        drag: RefCell::default(),
        cable: RefCell::default(),
        loose: Cell::default(),
        guides: Cell::default(),
        landed: RefCell::default(),
        animation: RefCell::default(),
        seen: RefCell::default(),
        words: RefCell::default(),
        reach: RefCell::default(),
        unplugged: RefCell::default(),
        closed: RefCell::default(),
        path_bar,
        paths: RefCell::default(),
        path_asked: Cell::default(),
        packet_bar,
        layers,
        player: RefCell::default(),
        capture: RefCell::default(),
        captured: RefCell::default(),
        watched: Cell::default(),
        ticking: Cell::default(),
        busy: RefCell::default(),
        looking: Cell::default(),
        look_again: Cell::default(),
        in_vain: Cell::default(),
        file: RefCell::default(),
        disk: RefCell::default(),
        monitor: RefCell::default(),
        closing: Cell::default(),
    });

    wire_actions(&ui, application);
    wire_tools(&ui, &tools);
    wire_drawing(&ui);
    let (asked, ended) = (ui.clone(), ui.clone());
    ui.path_bar.connect(move || asked.show_path(), move || ended.end_path());
    wire_packets(&ui, chosen);
    wire_pointer(&ui);
    wire_keys(&ui);
    wire_news(&ui, heard);
    wire_close(&ui);
    ui.set_file(file, disk);
    ui.changed();
    window.present();
    ui.area.grab_focus();

    let finding = ui.clone();
    ui.spawn(async move {
        finding.runner.find().await;
        finding.refresh();
        finding.look();
    });
}

/// Gives the keys of a shell to the terminal while someone types in it.
fn set_accels(application: &adw::Application, typing: bool) {
    for verb in Verb::all() {
        let accels = if typing { verb.accels_in_terminal() } else { verb.accels().to_vec() };
        application.set_accels_for_action(&format!("win.{}", verb.id()), &accels);
    }
}

fn wire_actions(ui: &Rc<Ui>, application: &adw::Application) {
    for verb in Verb::all() {
        let action = gio::SimpleAction::new(verb.id(), None);
        let handler = ui.clone();
        action.connect_activate(move |_, _| handler.run(verb));
        ui.window.add_action(&action);
    }
    set_accels(application, false);
    let shown = ui.clone();
    ui.banner.connect_button_clicked(move |_| {
        if shown.app.plan().is_ok() {
            shown.spawn(shown.clone().differences());
        } else {
            shown.run_command(Command::Plan);
        }
    });
}

fn wire_packets(ui: &Rc<Ui>, chosen: async_channel::Receiver<usize>) {
    let acts = ui.clone();
    ui.packet_bar.connect(move |does| acts.packets_do(does));
    let switched = ui.clone();
    ui.layers.housekeeping.connect_active_notify(move |s| {
        switched.player.borrow_mut().show_housekeeping(s.is_active());
        switched.show_packet();
        switched.play();
    });
    let shows = ui.clone();
    ui.spawn(async move {
        while let Ok(journey) = chosen.recv().await {
            shows.player.borrow_mut().show(journey);
            shows.show_packet();
            shows.play();
        }
    });
}

fn wire_tools(ui: &Rc<Ui>, tools: &gtk::Box) {
    for kind in Kind::ALL {
        let label = kind.title();
        let tip = format!("Add a {label} ({})", menu::letter(kind));
        let content = adw::ButtonContent::builder().icon_name(inspector::icon(kind)).label(label).build();
        let b = gtk::Button::builder().child(&content).tooltip_text(tip).build();
        let ui = ui.clone();
        b.connect_clicked(move |_| ui.add(kind, None, None));
        tools.append(&b);
    }
    tools.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    let content =
        adw::ButtonContent::builder().icon_name("network-transmit-symbolic").label("Packets").build();
    let packets = gtk::Button::builder().child(&content).tooltip_text("Watch Packets Travel (W)").build();
    packets.set_action_name(Some(&format!("win.{}", Verb::Lab(Command::Packets).id())));
    tools.append(&packets);
    tools.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    for (icon, own, tip) in [
        ("zoom-out-symbolic", Own::ZoomOut, "Zoom Out (Ctrl+−)"),
        ("zoom-fit-best-symbolic", Own::Fit, "Fit Drawing to Window (Ctrl+0)"),
        ("zoom-in-symbolic", Own::ZoomIn, "Zoom In (Ctrl++)"),
    ] {
        let name = format!("win.{}", Verb::Own(own).id());
        tools.append(&gtk::Button::builder().icon_name(icon).action_name(name).tooltip_text(tip).build());
    }

    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).halign(gtk::Align::Center).build();
    list.append(&gtk::Label::builder().label("Or start from an example").css_classes(["dim-label"]).build());
    for (label, text) in EXAMPLES {
        let b = gtk::Button::builder().label(label).css_classes(["flat"]).build();
        let ui = ui.clone();
        b.connect_clicked(move |_| ui.open_example(text));
        list.append(&b);
    }
    ui.empty.set_child(Some(&list));
}

fn wire_drawing(ui: &Rc<Ui>) {
    let painter = ui.clone();
    ui.area.set_draw_func(move |_, cr, _, _| painter.draw(cr));
    let resized = ui.clone();
    ui.area.connect_resize(move |_, _, height| {
        resized.packet_bar.fit_into(height);
        if resized.fitting.get() {
            resized.fit_now();
        }
    });
    let dark = ui.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| dark.area.queue_draw());
}

fn wire_pointer(ui: &Rc<Ui>) {
    let motion = gtk::EventControllerMotion::new();
    let moved = ui.clone();
    motion.connect_motion(move |_, x, y| {
        moved.pointer.set((x, y));
        if moved.loose.get() {
            return moved.pull_to(x, y);
        }
        let under = {
            let scene = moved.scene.borrow();
            let p = moved.world(x, y);
            // The dot is part of its node, or it would go away on the way there.
            scene.port_at(p).map(|n| Target::Node(n.to_string())).or_else(|| scene.target_at(p))
        };
        if *moved.hover.borrow() != under {
            moved.area.set_cursor_from_name(under.is_some().then_some("pointer"));
            moved.hover.replace(under);
            moved.area.queue_draw();
        }
    });
    let left = ui.clone();
    motion.connect_leave(move |_| {
        left.hover.replace(None);
        left.area.queue_draw();
    });
    ui.area.add_controller(motion);

    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    let begun = ui.clone();
    drag.connect_drag_begin(move |gesture, x, y| {
        begun.area.grab_focus();
        if begun.loose.get() {
            return begun.plug_in(x, y);
        }
        let p = begun.world(x, y);
        let (port, under) = {
            let scene = begun.scene.borrow();
            (scene.port_at(p).map(String::from), scene.target_at(p))
        };
        let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
        let next = match (port, &under) {
            (Some(node), _) => {
                begun.pull(&node, p);
                Drag::Cable
            }
            (_, Some(Target::Node(node))) if shift => {
                begun.pull(node, p);
                Drag::Cable
            }
            (_, Some(Target::Node(node))) => {
                let from = begun.scene.borrow().places[node];
                Drag::Node { name: node.clone(), from, moved: false }
            }
            _ => Drag::Pan { last: (0.0, 0.0), moved: false },
        };
        if let Some(Target::Node(node)) = &under
            && begun.path_bar.aims()
            && !matches!(next, Drag::Cable)
        {
            begun.path_bar.aim_at(node);
        } else if !matches!(next, Drag::Cable) && under.is_some() {
            begun.select(under);
        }
        begun.drag.replace(Some(next));
    });
    let dragged = ui.clone();
    drag.connect_drag_update(move |gesture, dx, dy| {
        let far = dx.hypot(dy) >= DRAG;
        match &mut *dragged.drag.borrow_mut() {
            Some(Drag::Node { name, from, moved }) if *moved || far => {
                *moved = true;
                let zoom = dragged.camera.get().zoom;
                let to = Position { x: from.x + dx / zoom, y: from.y + dy / zoom };
                let free = gesture.current_event_state().contains(gdk::ModifierType::ALT_MASK);
                let mut scene = dragged.scene.borrow_mut();
                let (to, guides) = if free { (to, Guides::default()) } else { scene.snap(name, to) };
                scene.show_at(name, to);
                dragged.guides.set(guides);
                dragged.area.queue_draw();
            }
            Some(Drag::Pan { last, moved }) if *moved || far => {
                *moved = true;
                let step = (dx - last.0, dy - last.1);
                *last = (dx, dy);
                dragged.pan(step.0, step.1);
            }
            Some(Drag::Cable) => {
                let (x, y) = gesture.start_point().unwrap_or_default();
                dragged.pull_to(x + dx, y + dy);
            }
            _ => {}
        }
    });
    let ended = ui.clone();
    drag.connect_drag_end(move |gesture, dx, dy| {
        ended.guides.set(Guides::default());
        match ended.drag.take() {
            Some(Drag::Node { name, moved: true, .. }) => {
                let to = ended.scene.borrow().places.get(&name).copied();
                if let Some(to) = to {
                    ended.edit(vec![Edit::Move { node: name, to }]);
                }
            }
            Some(Drag::Pan { moved: false, .. }) => {
                let (x, y) = gesture.start_point().unwrap_or_default();
                if ended.scene.borrow().target_at(ended.world(x, y)).is_none() {
                    ended.select(None);
                }
            }
            Some(Drag::Cable) => {
                let (x, y) = gesture.start_point().unwrap_or_default();
                // A click on the dot picks the cable up, and the next one plugs it in.
                if dx.hypot(dy) < DRAG {
                    ended.loose.set(true);
                } else {
                    ended.plug_in(x + dx, y + dy);
                }
            }
            _ => {}
        }
        ended.area.queue_draw();
    });
    let cancelled = ui.clone();
    drag.connect_cancel(move |_, _| {
        if cancelled.drag.take().is_some() {
            cancelled.guides.set(Guides::default());
            cancelled.drop_cable();
            cancelled.app_changed();
        }
    });
    ui.area.add_controller(drag);

    let middle = gtk::GestureDrag::new();
    middle.set_button(gdk::BUTTON_MIDDLE);
    let last = Rc::new(Cell::new((0.0, 0.0)));
    let start = last.clone();
    middle.connect_drag_begin(move |_, _, _| start.set((0.0, 0.0)));
    let panned = ui.clone();
    middle.connect_drag_update(move |_, dx, dy| {
        let (x, y) = last.replace((dx, dy));
        panned.pan(dx - x, dy - y);
    });
    ui.area.add_controller(middle);

    let twice = gtk::GestureClick::new();
    twice.set_button(gdk::BUTTON_PRIMARY);
    let opened = ui.clone();
    twice.connect_pressed(move |_, presses, x, y| {
        let node = matches!(opened.scene.borrow().target_at(opened.world(x, y)), Some(Target::Node(_)));
        if presses == 2 && node {
            opened.open_node();
        }
    });
    ui.area.add_controller(twice);

    let second = gtk::GestureClick::new();
    second.set_button(gdk::BUTTON_SECONDARY);
    let asked = ui.clone();
    second.connect_pressed(move |_, _, x, y| asked.menu_at(x, y));
    ui.area.add_controller(second);

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let scrolled = ui.clone();
    scroll.connect_scroll(move |controller, dx, dy| {
        // A notch of a wheel is 1, a touchpad counts pixels.
        let wheel = controller.unit() == gdk::ScrollUnit::Wheel;
        if controller.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
            scrolled.zoom(if wheel { 1.15f64 } else { 1.01 }.powf(-dy), scrolled.pointer.get());
        } else {
            let step = if wheel { 60.0 } else { 1.0 };
            scrolled.pan(-dx * step, -dy * step);
        }
        glib::Propagation::Stop
    });
    ui.area.add_controller(scroll);

    let pinch = gtk::GestureZoom::new();
    let before = Rc::new(Cell::new(1.0));
    let start = before.clone();
    pinch.connect_begin(move |_, _| start.set(1.0));
    let pinched = ui.clone();
    pinch.connect_scale_changed(move |gesture, scale| {
        let at = gesture.bounding_box_center().unwrap_or(pinched.pointer.get());
        pinched.zoom(scale / before.replace(scale), at);
    });
    ui.area.add_controller(pinch);
}

impl Ui {
    /// A terminal if the selected node runs, and otherwise what can be changed about it.
    fn open_node(self: &Rc<Self>) {
        let Some(Target::Node(node)) = self.selected.borrow().clone() else { return };
        if self.words.borrow().get(&node).is_some_and(|w| w.running) {
            self.run_command(Command::Exec);
        } else {
            self.run_command(Command::Rename);
        }
    }

    fn menu_at(self: &Rc<Self>, x: f64, y: f64) {
        let under = self.scene.borrow().target_at(self.world(x, y));
        let verbs: &[&[Verb]] = match under {
            Some(Target::Node(_)) => &menu::NODE,
            Some(Target::Link(_)) => &menu::LINK,
            None => return self.select(None),
        };
        self.select(under);
        let menu = gtk::PopoverMenu::from_model(Some(&inspector::sections(verbs)));
        menu.set_parent(&self.overlay);
        menu.set_has_arrow(false);
        menu.set_halign(gtk::Align::Start);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        // Its action runs after it closes, and needs it to be in the window still.
        let area = self.area.clone();
        menu.connect_closed(move |m| {
            // Before the action, which may give the keyboard to a terminal or a field.
            area.grab_focus();
            let m = m.clone();
            glib::idle_add_local_once(move || m.unparent());
        });
        menu.popup();
    }
}

fn wire_keys(ui: &Rc<Ui>) {
    let keys = gtk::EventControllerKey::new();
    let pressed = ui.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        let Some(key) = menu::canvas_key(key, mods) else { return glib::Propagation::Proceed };
        match key {
            CanvasKey::Add(kind) => pressed.add(kind, None, None),
            CanvasKey::Nudge(dx, dy) => {
                let node = match &*pressed.selected.borrow() {
                    Some(Target::Node(n)) => n.clone(),
                    _ => return glib::Propagation::Proceed,
                };
                if let Some(to) = pressed.scene.borrow().nudged(&node, dx, dy) {
                    pressed.edit(vec![Edit::Move { node, to }]);
                }
            }
            CanvasKey::Path => {
                // Through its action, which knows whether it can be done now.
                let id = Verb::Lab(Command::Path).id();
                gio::prelude::ActionGroupExt::activate_action(&pressed.window, id, None);
            }
            CanvasKey::Packets => {
                let id = Verb::Lab(Command::Packets).id();
                gio::prelude::ActionGroupExt::activate_action(&pressed.window, id, None);
            }
            CanvasKey::Play | CanvasKey::Step(_) if !pressed.packet_bar.is_open() => {
                return glib::Propagation::Proceed;
            }
            CanvasKey::Play => pressed.packets_do(Does::Toggle),
            CanvasKey::Step(by) => pressed.packets_do(if by < 0 { Does::Back } else { Does::On }),
            CanvasKey::Remove => pressed.remove_selected(),
            CanvasKey::Open => pressed.open_node(),
            CanvasKey::Cancel if pressed.cable.borrow().is_some() => pressed.drop_cable(),
            CanvasKey::Cancel if pressed.path_bar.root.is_visible() => pressed.end_path(),
            CanvasKey::Cancel if pressed.selected.borrow().is_none() && pressed.packet_bar.is_open() => {
                pressed.toggle_packets()
            }
            CanvasKey::Cancel => pressed.select(None),
        }
        glib::Propagation::Stop
    });
    ui.area.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    let (entered, left) = (ui.clone(), ui.clone());
    focus.connect_enter(move |_| entered.area.queue_draw());
    focus.connect_leave(move |_| left.area.queue_draw());
    ui.area.add_controller(focus);
}

fn wire_news(ui: &Rc<Ui>, heard: async_channel::Receiver<News>) {
    let (sender, changes) = async_channel::unbounded();
    ui.app.observe(Arc::new(Notifier(sender)));
    let changed = ui.clone();
    ui.spawn(async move {
        let mut name = changed.app.topology().name;
        while changes.recv().await.is_ok() {
            while changes.try_recv().is_ok() {}
            changed.changed();
            // A file edited by hand can turn into another lab.
            let now: Topology = changed.app.topology();
            if now.name != name {
                name = now.name;
                changed.look();
            }
        }
    });
    let listener = ui.clone();
    ui.spawn(async move {
        while let Ok(news) = heard.recv().await {
            listener.heard(news);
        }
    });
}

fn wire_close(ui: &Rc<Ui>) {
    // Told to end, by a logout for one: what follows the engine must not stay behind.
    for signal in [SIGINT, SIGTERM] {
        let ended = ui.clone();
        glib_unix::unix_signal_add_local_once(signal, move || {
            ended.runner.stop();
            drop(ended.capture.take());
            ended.window.application().expect("it is shown").quit();
        });
    }
    let closing = ui.clone();
    ui.window.connect_close_request(move |window| {
        if closing.closing.get() || !closing.app.is_dirty() {
            closing.runner.stop();
            drop(closing.capture.take());
            return glib::Propagation::Proceed;
        }
        let (ui, window) = (closing.clone(), window.clone());
        closing.spawn(async move {
            if ui.may_discard().await {
                ui.closing.set(true);
                window.close();
            }
        });
        glib::Propagation::Stop
    });
}

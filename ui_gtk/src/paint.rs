// SPDX-License-Identifier: GPL-3.0-or-later

//! The drawing: Pango on cairo, and nothing that needs a window. The same [`paint`] fills the
//! widget and `--render-to`'s picture, so what a test compares is what a person sees.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use libadwaita::gtk::{cairo, pango};
use networking_lab_core::{Family, Kind, Link, LinkKind, Position};
use networking_lab_engine::Reach;

use crate::scene::{Camera, Guides, PORT, SWITCH, Scene, TILE, Target, at, from_line, host_part, is_plain};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(f64, f64, f64);

fn rgb(hex: u32) -> Rgb {
    let part = |shift: u32| ((hex >> shift) & 0xff) as f64 / 255.0;
    Rgb(part(16), part(8), part(0))
}

/// libadwaita's colours, so the drawing belongs to the window around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    background: Rgb,
    dots: Rgb,
    text: Rgb,
    dim: Rgb,
    tile: Rgb,
    edge: Rgb,
    cable: Rgb,
    accent: Rgb,
    host: Rgb,
    router: Rgb,
    /// The kinds again, as lines on a pale tile.
    host_line: Rgb,
    router_line: Rgb,
    good: Rgb,
    bad: Rgb,
}

impl Palette {
    pub fn of(dark: bool) -> Palette {
        if dark {
            Palette {
                background: rgb(0x1d1d20),
                dots: rgb(0x34343a),
                text: rgb(0xf2f2f3),
                dim: rgb(0xa5a5ad),
                tile: rgb(0x36363a),
                edge: rgb(0x55555c),
                cable: rgb(0x75757e),
                accent: rgb(0x78aeed),
                host: rgb(0x2190a4),
                router: rgb(0x3584e4),
                host_line: rgb(0x7bdff4),
                router_line: rgb(0x99c1f1),
                good: rgb(0x78e9ab),
                bad: rgb(0xff938c),
            }
        } else {
            Palette {
                background: rgb(0xfafafb),
                dots: rgb(0xdddde1),
                text: rgb(0x2e2e33),
                dim: rgb(0x6c6c74),
                tile: rgb(0xffffff),
                edge: rgb(0xcfcfd5),
                cable: rgb(0xa3a3ac),
                accent: rgb(0x3584e4),
                host: rgb(0x2190a4),
                router: rgb(0x3584e4),
                host_line: rgb(0x2190a4),
                router_line: rgb(0x3584e4),
                good: rgb(0x007c3d),
                bad: rgb(0xc30000),
            }
        }
    }

    fn kind(&self, kind: Kind) -> Rgb {
        match kind {
            Kind::Host => self.host,
            Kind::Router => self.router,
        }
    }
}

/// What the engine says about a node, in its own words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub text: String,
    pub running: bool,
}

/// A cable that is being pulled.
#[derive(Clone, Debug, PartialEq)]
pub struct Cable {
    pub from: String,
    pub to: Position,
    /// What it plugs into when let go here.
    pub landing: Option<Target>,
    pub possible: Vec<Target>,
}

/// Everything about the picture that is not in the document.
#[derive(Clone, Copy, Default)]
pub struct Look<'a> {
    pub selected: Option<&'a Target>,
    pub hover: Option<&'a Target>,
    pub cable: Option<&'a Cable>,
    pub guides: Guides,
    pub words: Option<&'a HashMap<String, Word>>,
    pub reach: &'a [Reach],
    /// A node that has just landed, and how far it has grown.
    pub landed: Option<(&'a str, f64)>,
    pub focused: bool,
}

struct Pen<'a> {
    cr: &'a cairo::Context,
    layout: pango::Layout,
    colours: &'a Palette,
}

pub fn paint(
    cr: &cairo::Context,
    size: (f64, f64),
    camera: &Camera,
    scene: &Scene,
    look: &Look,
    colours: &Palette,
) {
    let pen = Pen { cr, layout: pangocairo::functions::create_layout(cr), colours };
    pen.colour(colours.background, 1.0);
    let _ = cr.paint();
    pen.dots(size, camera);

    let _ = cr.save();
    cr.translate(size.0 / 2.0, size.1 / 2.0);
    cr.scale(camera.zoom, camera.zoom);
    cr.translate(-camera.middle.x, -camera.middle.y);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    pen.guides(size, camera, look.guides);
    for (link, hub) in scene.links() {
        pen.link(scene, link, hub, look);
    }
    if let Some(cable) = look.cable
        && let Some(from) = scene.places.get(&cable.from)
    {
        pen.pulled(scene, cable, *from);
    }
    for (name, place) in &scene.places {
        pen.node(scene, name, *place, look);
    }
    if camera.zoom >= 0.55 {
        for (link, hub) in scene.links() {
            pen.ends(scene, link, hub);
        }
    }
    let _ = cr.restore();
}

/// How a thing is drawn while a cable is being pulled past it.
fn fade(look: &Look, target: &Target) -> f64 {
    match look.cable {
        Some(c) if !c.possible.contains(target) && *target != Target::Node(c.from.clone()) => 0.35,
        _ => 1.0,
    }
}

impl Pen<'_> {
    fn colour(&self, Rgb(r, g, b): Rgb, alpha: f64) {
        self.cr.set_source_rgba(r, g, b, alpha);
    }

    fn fill(&self, c: Rgb, alpha: f64) {
        self.colour(c, alpha);
        let _ = self.cr.fill_preserve();
    }

    fn stroke(&self, c: Rgb, alpha: f64, width: f64) {
        self.colour(c, alpha);
        self.cr.set_line_width(width);
        let _ = self.cr.stroke();
    }

    fn line(&self, a: (f64, f64), b: (f64, f64)) {
        self.cr.move_to(a.0, a.1);
        self.cr.line_to(b.0, b.1);
    }

    /// A rounded box around its middle.
    fn tile(&self, p: Position, w: f64, h: f64, r: f64) {
        let cr = self.cr;
        cr.new_sub_path();
        cr.arc(p.x + w - r, p.y - h + r, r, -PI / 2.0, 0.0);
        cr.arc(p.x + w - r, p.y + h - r, r, 0.0, PI / 2.0);
        cr.arc(p.x - w + r, p.y + h - r, r, PI / 2.0, PI);
        cr.arc(p.x - w + r, p.y - h + r, r, PI, 1.5 * PI);
        cr.close_path();
    }

    fn arrow(&self, a: (f64, f64), b: (f64, f64)) {
        self.line(a, b);
        let way = (b.1 - a.1).atan2(b.0 - a.0);
        for side in [2.5, -2.5] {
            self.line(b, (b.0 + 5.0 * (way + side).cos(), b.1 + 5.0 * (way + side).sin()));
        }
    }

    fn set_text(&self, text: &str, size: f64, bold: bool) -> (f64, f64) {
        let mut font = pango::FontDescription::from_string("Sans");
        font.set_absolute_size(size * f64::from(pango::SCALE));
        font.set_weight(if bold { pango::Weight::Bold } else { pango::Weight::Normal });
        self.layout.set_font_description(Some(&font));
        self.layout.set_text(text);
        let (w, h) = self.layout.size();
        (f64::from(w) / f64::from(pango::SCALE), f64::from(h) / f64::from(pango::SCALE))
    }

    /// Around a point.
    fn text(&self, p: Position, text: &str, size: f64, bold: bool, c: Rgb, alpha: f64) {
        let (w, h) = self.set_text(text, size, bold);
        self.colour(c, alpha);
        self.cr.move_to(p.x - w / 2.0, p.y - h / 2.0);
        pangocairo::functions::show_layout(self.cr, &self.layout);
    }

    fn dots(&self, size: (f64, f64), camera: &Camera) {
        // Far out the dots would run together, so only some are drawn.
        let step = if camera.zoom < 0.6 { 80.0 } else { 40.0 };
        let (low, high) = (camera.world(size, 0.0, 0.0), camera.world(size, size.0, size.1));
        self.colour(self.colours.dots, 1.0);
        let mut y = (low.y / step).floor() * step;
        while y <= high.y {
            let mut x = (low.x / step).floor() * step;
            while x <= high.x {
                let (sx, sy) = camera.screen(size, at(x, y));
                self.cr.rectangle(sx.round() - 1.0, sy.round() - 1.0, 2.0, 2.0);
                x += step;
            }
            y += step;
        }
        let _ = self.cr.fill();
    }

    fn guides(&self, size: (f64, f64), camera: &Camera, guides: Guides) {
        let (low, high) = (camera.world(size, 0.0, 0.0), camera.world(size, size.0, size.1));
        if let Some(x) = guides.x {
            self.line((x, low.y), (x, high.y));
        }
        if let Some(y) = guides.y {
            self.line((low.x, y), (high.x, y));
        }
        self.stroke(self.colours.accent, 0.6, 1.0 / camera.zoom);
    }

    fn link(&self, scene: &Scene, link: &Link, hub: Position, look: &Look) {
        let c = self.colours;
        let me = Target::Link(link.name.clone());
        let alpha = fade(look, &me);
        let selected = look.selected == Some(&me);
        let lit = selected || look.cable.is_some_and(|c| c.landing.as_ref() == Some(&me));
        let hover = look.cable.is_none() && look.hover == Some(&me);
        for end in link.members.iter().filter_map(|m| scene.places.get(&m.node)) {
            self.line((hub.x, hub.y), (end.x, end.y));
        }
        let (colour, width) = if lit { (c.accent, 3.5) } else { (c.cable, if hover { 3.5 } else { 2.5 }) };
        self.stroke(colour, alpha, width);

        let mut lines: Vec<(String, bool)> = link.subnets.iter().map(|s| (s.to_string(), false)).collect();
        let mut middle = hub;
        if !is_plain(link) {
            lines.insert(0, (link.name.clone(), true));
            if link.external {
                self.cloud(hub);
            } else {
                self.tile(hub, SWITCH.0, SWITCH.1, 7.0);
            }
            self.fill(c.tile, 1.0);
            self.stroke(if lit { c.accent } else { c.edge }, 1.0, if lit { 2.5 } else { 1.5 });
            if !link.external && link.kind == LinkKind::Segment {
                self.arrow((hub.x - 12.0, hub.y - 4.0), (hub.x + 12.0, hub.y - 4.0));
                self.arrow((hub.x + 12.0, hub.y + 4.0), (hub.x - 12.0, hub.y + 4.0));
                self.stroke(c.dim, alpha, 1.8);
            }
        }
        if lines.is_empty() {
            return;
        }
        let sizes: Vec<_> = lines.iter().map(|(t, bold)| self.set_text(t, 11.5, *bold)).collect();
        let wide = sizes.iter().map(|s| s.0).fold(0.0, f64::max);
        let high: f64 = sizes.iter().map(|s| s.1).sum();
        if !is_plain(link) {
            // Below, unless a cable is in the way there and not above.
            let off = SWITCH.1 + 8.0 + high / 2.0;
            let room = |y: f64| {
                let ends = link.members.iter().filter_map(|m| scene.places.get(&m.node));
                ends.map(|e| from_line(at(hub.x, y), hub, *e)).fold(f64::INFINITY, f64::min)
            };
            middle.y += if room(hub.y - off) > room(hub.y + off) + 1.0 { -off } else { off };
        }
        let mut y = middle.y - high / 2.0;
        // Beside a switch each line has a box of its own, to cover as little of a cable as possible.
        for ((text, bold), (w, h)) in lines.iter().zip(&sizes) {
            let p = at(middle.x, y + h / 2.0);
            let w = if is_plain(link) { wide } else { *w };
            self.tile(p, w / 2.0 + 6.0, h / 2.0 + 1.0, 5.0);
            self.fill(c.background, 0.93);
            self.cr.new_path();
            let colour = if lit {
                c.accent
            } else if *bold {
                c.text
            } else {
                c.dim
            };
            self.text(p, text, 11.5, *bold, colour, alpha);
            y += h;
        }
    }

    fn cloud(&self, p: Position) {
        let cr = self.cr;
        cr.new_sub_path();
        cr.arc(p.x - 16.0, p.y + 4.0, 10.0, PI / 2.0, 1.45 * PI);
        cr.arc(p.x - 3.0, p.y - 6.0, 13.0, 1.1 * PI, 1.8 * PI);
        cr.arc(p.x + 14.0, p.y + 2.0, 12.0, 1.4 * PI, PI / 2.0);
        cr.close_path();
    }

    fn pulled(&self, scene: &Scene, cable: &Cable, from: Position) {
        let c = self.colours;
        let end = match &cable.landing {
            Some(Target::Node(n)) => scene.places.get(n).copied(),
            Some(Target::Link(l)) => scene.links().find(|(x, _)| x.name == *l).map(|(_, hub)| hub),
            None => None,
        };
        let to = end.unwrap_or(cable.to);
        self.line((from.x, from.y), (to.x, to.y));
        if end.is_none() {
            self.cr.set_dash(&[2.0, 7.0], 0.0);
        }
        self.stroke(c.accent, 1.0, 3.5);
        self.cr.set_dash(&[], 0.0);
        self.cr.arc(to.x, to.y, 6.0, 0.0, TAU);
        self.fill(c.accent, 1.0);
        self.cr.new_path();
    }

    fn node(&self, scene: &Scene, name: &str, p: Position, look: &Look) {
        let c = self.colours;
        let me = Target::Node(name.to_string());
        let kind = scene.topology.nodes[name].kind;
        let word = look.words.and_then(|w| w.get(name));
        let running = word.is_some_and(|w| w.running);
        let alpha = fade(look, &me);
        let landing = look.cable.is_some_and(|c| c.landing.as_ref() == Some(&me));
        let selected = look.selected == Some(&me);
        let hover = look.hover == Some(&me);

        let _ = self.cr.save();
        if let Some((_, grown)) = look.landed.filter(|(n, _)| *n == name) {
            self.cr.translate(p.x, p.y);
            self.cr.scale(grown, grown);
            self.cr.translate(-p.x, -p.y);
        }
        // A soft shadow, in three steps rather than a blur.
        for (grow, dark) in [(3.0, 0.03), (2.0, 0.04), (1.0, 0.06)] {
            self.tile(at(p.x, p.y + 1.5), TILE + grow, TILE + grow, 15.0 + grow);
            self.fill(rgb(0), dark * alpha);
            self.cr.new_path();
        }
        // Opaque first, so that cables end at the tile even where it is faded.
        self.tile(p, TILE, TILE, 15.0);
        self.fill(c.background, 1.0);
        self.fill(if running { c.kind(kind) } else { c.tile }, alpha);
        self.stroke(if running { c.kind(kind) } else { c.edge }, alpha, 1.5);
        if selected || landing {
            self.tile(p, TILE + 4.0, TILE + 4.0, 19.0);
            self.stroke(c.accent, if look.focused || landing { 1.0 } else { 0.55 }, 2.5);
        } else if hover && look.cable.is_none() {
            self.tile(p, TILE + 3.0, TILE + 3.0, 18.0);
            self.stroke(c.accent, 0.45, 2.0);
        }
        self.glyph(kind, p);
        let line = match kind {
            _ if running => rgb(0xffffff),
            Kind::Host => c.host_line,
            Kind::Router => c.router_line,
        };
        self.stroke(line, alpha, 2.4);

        if (hover || selected) && look.cable.is_none() {
            self.cr.arc(p.x + PORT.0, p.y + PORT.1, 8.0, 0.0, TAU);
            self.fill(c.accent, 1.0);
            self.stroke(c.background, 1.0, 2.0);
            self.line((p.x + PORT.0 - 3.5, p.y + PORT.1), (p.x + PORT.0 + 3.5, p.y + PORT.1));
            self.line((p.x + PORT.0, p.y + PORT.1 - 3.5), (p.x + PORT.0, p.y + PORT.1 + 3.5));
            self.stroke(rgb(0xffffff), 1.0, 1.8);
        }
        let _ = self.cr.restore();

        let mut y = p.y + TILE + 13.0;
        self.halo(at(p.x, y), name, 13.5, true, c.text, alpha);
        y += 17.0;
        let from = match look.selected {
            Some(Target::Node(n)) if n != name => Some(n),
            _ => None,
        };
        let answers: Vec<&Reach> =
            look.reach.iter().filter(|r| r.to == name && Some(&r.from) == from).collect();
        if !answers.is_empty() {
            let say = |r: &&Reach| format!("{} {}", r.family, if r.ok { "✓" } else { "✗" });
            let text = answers.iter().map(say).collect::<Vec<_>>().join("  ");
            let good = answers.iter().all(|r| r.ok);
            self.halo(at(p.x, y), &text, 11.5, true, if good { c.good } else { c.bad }, alpha);
        } else if let Some(word) = word {
            self.halo(at(p.x, y), &word.text, 11.5, false, if word.running { c.dim } else { c.bad }, alpha);
        }
    }

    /// Text that stays readable where a cable passes under it.
    fn halo(&self, p: Position, text: &str, size: f64, bold: bool, c: Rgb, alpha: f64) {
        let (w, h) = self.set_text(text, size, bold);
        self.tile(p, w / 2.0 + 4.0, h / 2.0, 5.0);
        self.fill(self.colours.background, 0.85);
        self.cr.new_path();
        self.text(p, text, size, bold, c, alpha);
    }

    fn glyph(&self, kind: Kind, p: Position) {
        match kind {
            Kind::Host => {
                self.tile(at(p.x, p.y - 3.0), 14.0, 10.0, 3.0);
                self.line((p.x, p.y + 7.0), (p.x, p.y + 13.0));
                self.line((p.x - 7.0, p.y + 13.0), (p.x + 7.0, p.y + 13.0));
            }
            Kind::Router => {
                self.arrow((p.x - 4.0, p.y), (p.x - 16.0, p.y));
                self.arrow((p.x + 4.0, p.y), (p.x + 16.0, p.y));
                self.arrow((p.x, p.y - 16.0), (p.x, p.y - 4.0));
                self.arrow((p.x, p.y + 16.0), (p.x, p.y + 4.0));
            }
        }
    }

    /// The host parts of the addresses where a link plugs in: IPv4 on one side, IPv6 on the other.
    fn ends(&self, scene: &Scene, link: &Link, hub: Position) {
        for m in &link.members {
            let Some(p) = scene.places.get(&m.node) else { continue };
            let Some(i) = scene.plan.node(&m.node).and_then(|n| n.interface_on(&link.name)) else { continue };
            let far = (hub.x - p.x).hypot(hub.y - p.y);
            if far < TILE * 2.0 {
                continue;
            }
            let (dx, dy) = ((hub.x - p.x) / far, (hub.y - p.y) / far);
            // Up for IPv4, or to the left where the cable goes straight up or down.
            let side = if dx.abs() < 1e-6 { (-1.0, 0.0) } else { (dy * dx.signum(), -dx.abs()) };
            for (family, way) in [(Family::V4, 1.0), (Family::V6, -1.0)] {
                let Some(address) = i.address(family) else { continue };
                let text = host_part(address);
                let (w, _) = self.set_text(&text, 11.0, false);
                let along = TILE / dx.abs().max(dy.abs()) + 7.0 + dx.abs() * w / 2.0 + dy.abs() * 8.0;
                // Downwards the name of the node comes first.
                let along = along + if dy > 0.5 { 36.0 * dy } else { 0.0 };
                if along > far * 0.6 {
                    continue;
                }
                let across = 9.0 + side.0.abs() * w / 2.0;
                let q =
                    at(p.x + dx * along + side.0 * way * across, p.y + dy * along + side.1 * way * across);
                self.text(q, &text, 11.0, false, self.colours.dim, 1.0);
            }
        }
    }
}

/// `--render-to`: the drawing fitted into a picture, with no display.
pub fn render_to_png(
    scene: &Scene,
    (width, height): (i32, i32),
    look: &Look,
    dark: bool,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    let surface =
        cairo::ImageSurface::create(cairo::Format::Rgb24, width, height).map_err(|e| e.to_string())?;
    let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;
    let size = (f64::from(width), f64::from(height));
    paint(&cr, size, &Camera::fit(size, scene.bounds()), scene, look, &Palette::of(dark));
    drop(cr);
    surface.write_to_png(out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use networking_lab_core::App;

    fn png(look: &Look, dark: bool) -> Vec<u8> {
        let app = App::new();
        app.open(include_str!("../../examples/internet.toml")).unwrap();
        let mut out = Vec::new();
        render_to_png(&Scene::new(&app), (500, 300), look, dark, &mut out).unwrap();
        out
    }

    #[test]
    fn a_picture_is_the_same_every_time_and_different_in_the_dark() {
        let plain = Look::default();
        assert_eq!(png(&plain, false), png(&plain, false));
        assert_ne!(png(&plain, false), png(&plain, true));
    }

    #[test]
    fn what_is_selected_running_or_being_connected_shows() {
        let plain = png(&Look::default(), false);
        let edge = Target::Node("edge".into());
        assert_ne!(plain, png(&Look { selected: Some(&edge), ..Look::default() }, false));
        let words = HashMap::from([("edge".to_string(), Word { text: "running".into(), running: true })]);
        assert_ne!(plain, png(&Look { words: Some(&words), ..Look::default() }, false));
        let cable = Cable { from: "edge".into(), to: at(0.0, 90.0), landing: None, possible: vec![] };
        assert_ne!(plain, png(&Look { cable: Some(&cable), ..Look::default() }, false));
    }
}

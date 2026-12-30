// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The drawer below the drawing: the engine's commands, and a tab for each terminal and each log.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use libadwaita as adw;
use libadwaita::gtk::{self, gdk, gio, glib};

use vte4::prelude::*;

/// Its height when it is first opened. After that it is what someone dragged it to.
const HEIGHT: i32 = 260;
/// A terminal that ended before anyone can have typed something did not work.
const SOON: Duration = Duration::from_secs(2);
const SCROLLBACK: std::ffi::c_long = 10_000;

const NO_CURSOR: &str = "\x1b[?25l";

/// GNOME's, as its own terminals have them.
const COLOURS: [&str; 16] = [
    "#241f31", "#c01c28", "#26a269", "#a2734c", "#1e78e4", "#9841bb", "#0a8dac", "#c0bfbc", "#5e5c64",
    "#ed333b", "#2ec27e", "#e5a50a", "#51a1ff", "#c061cb", "#2190a4", "#f6f5f4",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Terminal,
    Logs,
}

/// What a tab is about. There is one of each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub kind: Kind,
    pub lab: String,
    pub node: String,
}

/// What becomes of a tab whose command ended.
#[derive(Debug, PartialEq)]
enum After {
    Close,
    Say(String),
}

fn after(kind: Kind, status: i32, ran: Duration) -> After {
    match kind {
        Kind::Logs if status == 0 => After::Say("The node stopped, and its output ends here.".into()),
        Kind::Terminal if status == 0 || ran > SOON => After::Close,
        _ => After::Say(format!("It ended with exit status {status}.")),
    }
}

/// From what `waitpid` says to the number a shell shows.
fn exit_status(wait: i32) -> i32 {
    match wait & 0x7f {
        0 => (wait >> 8) & 0xff,
        signal => 128 + signal,
    }
}

struct Tab {
    about: About,
    page: adw::TabPage,
    terminal: vte4::Terminal,
    alive: Rc<Cell<bool>>,
}

pub struct Drawer {
    /// The drawing above and the drawer below, with a handle between them.
    pub paned: gtk::Paned,
    root: gtk::Box,
    view: adw::TabView,
    commands: adw::TabPage,
    log: gtk::TextView,
    tabs: RefCell<Vec<Tab>>,
    placed: Cell<bool>,
    drawing: gtk::DrawingArea,
    /// Told when a terminal gets or loses the keyboard.
    typing: Box<dyn Fn(bool)>,
}

impl Drawer {
    /// Below `above`, giving the keyboard to `drawing` when it goes.
    pub fn new(
        above: &impl IsA<gtk::Widget>,
        drawing: &gtk::DrawingArea,
        typing: impl Fn(bool) + 'static,
    ) -> Rc<Drawer> {
        let style = gtk::CssProvider::new();
        style.load_from_string("vte-terminal { padding: 8px 12px; }");
        let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
        gtk::style_context_add_provider_for_display(&drawing.display(), &style, priority);
        let log = gtk::TextView::builder()
            .editable(false)
            .monospace(true)
            .left_margin(12)
            .right_margin(12)
            .top_margin(8)
            .bottom_margin(8)
            .wrap_mode(gtk::WrapMode::WordChar)
            .build();
        // Alt and a digit belong to the shell inside.
        let view = adw::TabView::builder().vexpand(true).build();
        view.set_shortcuts(adw::TabViewShortcuts::CONTROL_TAB | adw::TabViewShortcuts::CONTROL_SHIFT_TAB);
        let commands = view.append_pinned(&gtk::ScrolledWindow::builder().child(&log).build());
        commands.set_title("Commands");
        commands.set_icon(Some(&gio::ThemedIcon::new("view-list-symbolic")));

        let hide = gtk::Button::builder()
            .icon_name("pan-down-symbolic")
            .tooltip_text("Hide")
            .has_frame(false)
            .build();
        let bar = adw::TabBar::builder()
            .view(&view)
            .autohide(false)
            .expand_tabs(false)
            .end_action_widget(&hide)
            .build();
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).build();
        root.set_size_request(-1, 130);
        root.append(&bar);
        root.append(&view);
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(above)
            .end_child(&root)
            .resize_end_child(false)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .vexpand(true)
            .build();

        let drawer = Rc::new(Drawer {
            paned,
            root,
            view,
            commands,
            log,
            tabs: RefCell::default(),
            placed: Cell::default(),
            drawing: drawing.clone(),
            typing: Box::new(typing),
        });
        let hidden = Rc::downgrade(&drawer);
        hide.connect_clicked(move |_| {
            if let Some(drawer) = hidden.upgrade() {
                drawer.hide();
            }
        });
        let closed = Rc::downgrade(&drawer);
        drawer.view.connect_close_page(move |view, page| {
            if let Some(drawer) = closed.upgrade() {
                let watched = page.is_selected();
                // Dropping the terminal hangs up on what runs in it.
                drawer.tabs.borrow_mut().retain(|t| t.page != *page);
                view.close_page_finish(page, !page.is_pinned());
                if watched && drawer.tabs.borrow().is_empty() {
                    drawer.hide();
                }
            }
            glib::Propagation::Stop
        });
        let turned = Rc::downgrade(&drawer);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(drawer) = turned.upgrade() {
                drawer.tabs.borrow().iter().for_each(|t| colour(&t.terminal));
            }
        });
        drawer
    }

    fn show(&self, page: &adw::TabPage) {
        self.view.set_selected_page(page);
        self.root.set_visible(true);
        if !self.placed.replace(true) {
            self.paned.set_position((self.paned.height() - HEIGHT).max(0));
        }
    }

    fn hide(&self) {
        self.root.set_visible(false);
        self.drawing.grab_focus();
    }

    /// The commands come up, or go if they are what is shown.
    pub fn toggle_commands(&self) {
        if self.root.is_visible() && self.commands.is_selected() {
            self.hide();
        } else {
            self.show(&self.commands);
            self.log.grab_focus();
            self.show_last_line();
        }
    }

    pub fn print(&self, text: &str) {
        let buffer = self.log.buffer();
        buffer.insert(&mut buffer.end_iter(), text);
        self.show_last_line();
    }

    fn show_last_line(&self) {
        let buffer = self.log.buffer();
        let end = buffer.create_mark(None, &buffer.end_iter(), false);
        self.log.scroll_to_mark(&end, 0.0, true, 0.0, 1.0);
        buffer.delete_mark(&end);
    }

    /// Brings back the tab that is already about this, if its command still runs.
    pub fn back_to(&self, about: &About) -> bool {
        let tabs = self.tabs.borrow();
        let Some(tab) = tabs.iter().find(|t| t.about == *about && t.alive.get()) else { return false };
        self.show(&tab.page);
        tab.terminal.grab_focus();
        true
    }

    /// Runs a command in a tab of its own.
    pub fn open(self: &Rc<Self>, about: About, argv: &[String]) {
        let ended = self.tabs.borrow().iter().find(|t| t.about == about).map(|t| t.page.clone());
        let terminal = vte4::Terminal::builder()
            .scrollback_lines(SCROLLBACK as u32)
            .scroll_on_keystroke(true)
            .audible_bell(false)
            .input_enabled(about.kind == Kind::Terminal)
            .build();
        colour(&terminal);
        if about.kind == Kind::Logs {
            // A node may have written nothing, and an empty tab would look broken.
            terminal.feed(format!("{NO_CURSOR}\x1b[2m$ {}\x1b[0m\r\n", argv.join(" ")).as_bytes());
        }
        self.wire_keys(&terminal, about.kind);
        let page = self.view.append(&gtk::ScrolledWindow::builder().child(&terminal).build());
        let (title, icon) = match about.kind {
            Kind::Terminal => (about.node.clone(), "utilities-terminal-symbolic"),
            Kind::Logs => (format!("Logs of {}", about.node), "text-x-generic-symbolic"),
        };
        page.set_title(&title);
        page.set_tooltip(&glib::markup_escape_text(&argv.join(" ")));
        page.set_icon(Some(&gio::ThemedIcon::new(icon)));

        let alive = Rc::new(Cell::new(true));
        let (kind, since) = (about.kind, Instant::now());
        let (drawer, of, living) = (Rc::downgrade(self), page.clone(), alive.clone());
        terminal.connect_child_exited(move |terminal, wait| {
            living.set(false);
            let Some(drawer) = drawer.upgrade() else { return };
            match after(kind, exit_status(wait), since.elapsed()) {
                // It may be closing already, and that is what ended the command.
                After::Close if drawer.tabs.borrow().iter().any(|t| t.page == of) => {
                    drawer.view.close_page(&of)
                }
                After::Close => {}
                After::Say(why) => say(terminal, &why),
            }
        });
        self.tabs.borrow_mut().push(Tab {
            about,
            page: page.clone(),
            terminal: terminal.clone(),
            alive: alive.clone(),
        });
        if let Some(ended) = ended {
            self.view.close_page(&ended);
        }
        self.show(&page);
        terminal.grab_focus();

        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let told = terminal.clone();
        terminal.spawn_async(
            vte4::PtyFlags::DEFAULT,
            None,
            &argv,
            &[],
            glib::SpawnFlags::SEARCH_PATH,
            || {},
            -1,
            None::<&gio::Cancellable>,
            move |result| {
                if let Err(e) = result {
                    alive.set(false);
                    say(&told, e.message());
                }
            },
        );
    }

    fn wire_keys(self: &Rc<Self>, terminal: &vte4::Terminal, kind: Kind) {
        let actions = gio::SimpleActionGroup::new();
        let act = |name: &str, enabled: bool, does: fn(&vte4::Terminal)| {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(enabled);
            let of = terminal.downgrade();
            action.connect_activate(move |_, _| of.upgrade().iter().for_each(does));
            actions.add_action(&action);
        };
        act("copy", true, |t| t.copy_clipboard_format(vte4::Format::Text));
        act("paste", kind == Kind::Terminal, |t| t.paste_clipboard());
        act("select-all", true, |t| t.select_all());
        terminal.insert_action_group("terminal", Some(&actions));
        let menu = gio::Menu::new();
        for (label, action) in [("Copy", "copy"), ("Paste", "paste"), ("Select All", "select-all")] {
            menu.append(Some(label), Some(&format!("terminal.{action}")));
        }
        terminal.set_context_menu_model(Some(&menu));

        let keys = gtk::ShortcutController::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (key, action) in [("<Control><Shift>c", "copy"), ("<Control><Shift>v", "paste")] {
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(key),
                Some(gtk::NamedAction::new(&format!("terminal.{action}"))),
            ));
        }
        terminal.add_controller(keys);

        let focus = gtk::EventControllerFocus::new();
        let (entered, left) = (Rc::downgrade(self), Rc::downgrade(self));
        focus.connect_enter(move |_| entered.upgrade().iter().for_each(|d| (d.typing)(true)));
        focus.connect_leave(move |_| left.upgrade().iter().for_each(|d| (d.typing)(false)));
        terminal.add_controller(focus);
    }
}

/// The last words in a tab, which takes no more input.
fn say(terminal: &vte4::Terminal, what: &str) {
    terminal.set_input_enabled(false);
    // On a line of its own, and dim.
    terminal.feed(format!("\r\n\x1b[2m{}\x1b[0m{NO_CURSOR}", what.replace('\n', "\r\n")).as_bytes());
}

fn colour(terminal: &vte4::Terminal) {
    let rgba = |c: &str| gdk::RGBA::parse(c).expect("a colour");
    let (text, behind) = match adw::StyleManager::default().is_dark() {
        true => (rgba("#ffffff"), rgba("#1d1d20")),
        false => (rgba("#1e1e1e"), rgba("#ffffff")),
    };
    let palette = COLOURS.map(rgba);
    terminal.set_colors(Some(&text), Some(&behind), &palette.each_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_goes_when_it_is_left_and_stays_when_it_never_worked() {
        let (soon, later) = (Duration::from_millis(300), Duration::from_secs(60));
        // `exit` hands on what the last command said, so a number alone means nothing.
        assert_eq!(after(Kind::Terminal, 0, soon), After::Close);
        assert_eq!(after(Kind::Terminal, 1, later), After::Close);
        assert_eq!(after(Kind::Terminal, 127, soon), After::Say("It ended with exit status 127.".into()));
    }

    #[test]
    fn logs_stay_to_be_read() {
        for status in [0, 1] {
            assert!(matches!(after(Kind::Logs, status, Duration::from_secs(60)), After::Say(_)));
        }
    }

    #[test]
    fn a_wait_status_is_read_as_a_shell_does() {
        assert_eq!((exit_status(0), exit_status(127 << 8), exit_status(9)), (0, 127, 137));
    }
}

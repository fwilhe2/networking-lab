// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! A window over the window, for one file that is placed in a node.

use std::rc::Rc;

use libadwaita as adw;
use libadwaita::gtk::{self, glib};
use networking_lab_core::{Edit, NodeChange};

use adw::prelude::*;

use crate::window::Ui;

/// Edits a file that is there, or a new one if there is no path.
pub fn open(ui: &Rc<Ui>, node: &str, file: Option<(&str, &str)>) {
    let (path, content) = file.unwrap_or_default();
    let view = gtk::TextView::builder()
        .monospace(true)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();
    let buffer = view.buffer();
    buffer.set_text(content);
    buffer.place_cursor(&buffer.start_iter());
    let place = adw::EntryRow::builder().title("Path in the node, like /etc/motd").text(path).build();
    let top = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    top.append(&place);

    let cancel = gtk::Button::with_mnemonic("_Cancel");
    let save = gtk::Button::builder()
        .label("_Save")
        .use_underline(true)
        .css_classes(["suggested-action"])
        .sensitive(false)
        .build();
    let header =
        adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let page = adw::ToolbarView::new();
    page.add_top_bar(&header);
    page.add_top_bar(&top);
    page.set_top_bar_style(adw::ToolbarStyle::RaisedBorder);
    page.set_content(Some(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).build()));
    let title = if file.is_some() { format!("File in {node}") } else { format!("New File in {node}") };
    let dialog =
        adw::Dialog::builder().title(title).content_width(760).content_height(560).child(&page).build();

    // Something typed is not lost by a stray Escape.
    let text = |b: &gtk::TextBuffer| b.text(&b.start_iter(), &b.end_iter(), true);
    let changed = {
        let (dialog, save, place, buffer) = (dialog.clone(), save.clone(), place.clone(), buffer.clone());
        let was = (path.to_string(), content.to_string());
        move || {
            let same = place.text() == was.0 && text(&buffer) == was.1;
            dialog.set_can_close(same);
            save.set_sensitive(!same && !place.text().is_empty());
        }
    };
    let on_text = changed.clone();
    buffer.connect_changed(move |_| on_text());
    place.connect_changed(move |_| changed());
    dialog.connect_close_attempt(|dialog| {
        let (dialog, ask) = (dialog.clone(), adw::AlertDialog::new(Some("Discard Changes?"), None));
        ask.add_responses(&[("cancel", "_Keep Editing"), ("discard", "_Discard")]);
        ask.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        ask.set_close_response("cancel");
        glib::spawn_future_local(async move {
            if ask.choose_future(Some(&dialog)).await == "discard" {
                dialog.force_close();
            }
        });
    });

    let closed = dialog.clone();
    cancel.connect_clicked(move |_| {
        closed.close();
    });
    let (u, closed, node, was) = (ui.clone(), dialog.clone(), node.to_string(), path.to_string());
    let at = place.clone();
    save.connect_clicked(move |_| {
        let mut content = text(&buffer).to_string();
        // Programs expect a last line to end.
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        let path = at.text().trim().to_string();
        let set = |path: String, content| Edit::SetNode {
            node: node.clone(),
            change: NodeChange::File { path, content },
        };
        let mut edits = Vec::new();
        if !was.is_empty() && was != path {
            edits.push(set(was.clone(), None));
        }
        edits.push(set(path, Some(content)));
        if u.edit(edits) {
            closed.force_close();
        }
    });
    dialog.present(Some(&ui.window));
    if file.is_some() {
        view.grab_focus();
    } else {
        place.grab_focus();
    }
}

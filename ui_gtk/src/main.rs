// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Networking Lab as a GNOME application. `doc/shells/gtk.md` says how it should feel.

mod args;
mod drawer;
mod file_editor;
mod inspector;
mod lab;
mod layers;
mod licences;
mod menu;
mod packet_bar;
mod paint;
mod path_bar;
mod player;
mod scene;
mod window;

use std::process::ExitCode;
use std::sync::Arc;

use libadwaita as adw;
use libadwaita::gtk::{gio, glib};
use networking_lab_core::App;

use adw::prelude::*;

fn main() -> ExitCode {
    let args = match args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprint!("networking-lab-gtk: {message}\n\n{}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("networking-lab-gtk: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: args::Args) -> Result<ExitCode, String> {
    let app = Arc::new(App::new());
    if let Some(path) = &args.file {
        if path.exists() {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            app.open(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            // A name that is no name for a lab leaves the lab with the usual one.
            let _ = app.create(&path.file_stem().unwrap_or_default().to_string_lossy());
        }
    }
    if let Some(out) = &args.render_to {
        let mut file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
        paint::render_to_png(
            &scene::Scene::new(&app),
            args.size,
            &paint::Look::default(),
            args.dark,
            &mut file,
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    // One process per window: another file opens another, with a document of its own.
    let application = adw::Application::builder()
        .application_id(window::APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let file = args.file;
    application.connect_activate(move |a| window::build(a, app.clone(), file.clone()));
    match application.run_with_args::<&str>(&[]) {
        glib::ExitCode::SUCCESS => Ok(ExitCode::SUCCESS),
        _ => Ok(ExitCode::FAILURE),
    }
}

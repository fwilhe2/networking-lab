// SPDX-License-Identifier: GPL-3.0-or-later

//! Between the window and the engine. An engine call can take minutes, so each runs on a worker
//! thread; what it does meanwhile comes back over a channel the window drains.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::sync::Arc;

use libadwaita::gtk::gio;
use networking_lab_engine::{CommandObserver, Engine, EngineError, Lab, Record, Watch};

pub enum News {
    /// The engine was asked to change something.
    Runs(String),
    Ran(Record),
    /// A node of the lab started, stopped or went away.
    Moved,
}

struct Teller(async_channel::Sender<News>);

impl CommandObserver for Teller {
    fn starts(&self, command: &str, changes: bool) {
        if changes {
            let _ = self.0.send_blocking(News::Runs(command.to_string()));
        }
    }
    fn ended(&self, record: &Record) {
        if record.changes {
            let _ = self.0.send_blocking(News::Ran(record.clone()));
        }
    }
}

pub struct Runner {
    news: async_channel::Sender<News>,
    engine: RefCell<Result<Arc<Engine>, String>>,
    following: RefCell<Option<(String, Watch)>>,
}

/// Runs something slow without stopping the window.
async fn away<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    gio::spawn_blocking(f).await.map_err(|_| "an engine call panicked".to_string())
}

impl Runner {
    pub fn new(news: async_channel::Sender<News>) -> Runner {
        let engine = RefCell::new(Err("Looking for podman or docker".to_string()));
        Runner { news, engine, following: RefCell::default() }
    }

    /// Finds the engine, as the command line does.
    pub async fn find(&self) {
        let wanted = std::env::var("NETWORKING_LAB_ENGINE").ok().filter(|e| !e.is_empty());
        let found = away(move || Engine::find(wanted.as_deref())).await;
        let found = found.and_then(|e| e.map_err(|e| e.to_string()));
        *self.engine.borrow_mut() = found.map(|engine| {
            engine.observe(Arc::new(Teller(self.news.clone())));
            Arc::new(engine)
        });
    }

    /// The engine, or why there is none.
    pub fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine.borrow().clone()
    }

    pub async fn ask<T: Send + 'static>(
        &self,
        lab: &str,
        f: impl FnOnce(&Lab) -> Result<T, EngineError> + Send + 'static,
    ) -> Result<T, String> {
        let lab = Lab::new(self.engine()?, lab);
        away(move || f(&lab)).await?.map_err(|e| e.to_string())
    }

    /// Hears about one lab at a time.
    pub async fn follow(&self, lab: &str) {
        if self.following.borrow().as_ref().is_some_and(|(l, _)| l == lab) {
            return;
        }
        self.stop();
        let news = self.news.clone();
        let tell = move |_| {
            let _ = news.send_blocking(News::Moved);
        };
        if let Ok(watch) = self.ask(lab, move |l| l.watch(tell)).await {
            *self.following.borrow_mut() = Some((lab.to_string(), watch));
        }
    }

    /// Ends the process that reports events. It would outlive the window.
    pub fn stop(&self) {
        self.following.borrow_mut().take();
    }
}

/// How to run a command in a terminal, best first: what the desktop is set to, then what is common.
fn terminals(command: &[String]) -> Vec<Vec<OsString>> {
    let with = |before: &[&str]| {
        before.iter().map(|b| b.to_string()).chain(command.iter().cloned()).map(OsString::from).collect()
    };
    vec![
        with(&["xdg-terminal-exec"]),
        with(&["ptyxis", "--"]),
        with(&["kgx", "--"]),
        with(&["gnome-terminal", "--"]),
        with(&["konsole", "-e"]),
        with(&["xterm", "-e"]),
    ]
}

pub fn open_terminal(command: &[String]) -> Result<(), String> {
    let started = terminals(command).iter().any(|argv| {
        let argv: Vec<&OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
        gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE).is_ok()
    });
    if started { Ok(()) } else { Err("no terminal program found".to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_reaches_the_terminal_in_one_piece() {
        let command = ["podman", "exec", "-it", "demo-r1", "vtysh"].map(String::from);
        for argv in terminals(&command) {
            assert!(argv.ends_with(&command.clone().map(OsString::from)));
        }
    }
}

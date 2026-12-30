// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The open document. A shell holds one of these per window and no state of its own.
//!
//! Every `pub fn` in `impl App` is a capability, and `cli/tests/parity.rs` fails unless the
//! command line can reach it.
//!
//! There is no I/O: the shell reads and writes files, because a browser has none.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::edit::{self, Edit};
use crate::plan::{Plan, plan};
use crate::topology::{ParseError, Topology, is_name};

/// Told that something changed, never what: it reads back what it draws. Called on the thread
/// that made the change, with no lock held.
pub trait Observer: Send + Sync {
    fn changed(&self);
}

/// What a process that exits hands to the next, so that `undo` on the command line has
/// something to undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The text this history belongs to. If the file has changed since, the history is void.
    text: String,
    undo: Vec<String>,
    redo: Vec<String>,
}

struct State {
    text: String,
    topology: Topology,
    saved: String,
    // Whole texts, not inverse edits: a topology is a few kilobytes, and undo that restores
    // the exact bytes cannot get a comment wrong.
    undo: Vec<String>,
    redo: Vec<String>,
}

pub struct App {
    state: RwLock<State>,
    observers: RwLock<Vec<Arc<dyn Observer>>>,
}

/// An empty topology, for a new window.
fn blank(name: &str) -> String {
    format!("name = \"{name}\"\n\n[nodes]\n")
}

impl Default for App {
    fn default() -> App {
        App::new()
    }
}

impl App {
    pub fn new() -> App {
        let text = blank("lab");
        let topology = text.parse().expect("a blank topology is valid");
        let state = State { saved: text.clone(), text, topology, undo: Vec::new(), redo: Vec::new() };
        App { state: RwLock::new(state), observers: RwLock::default() }
    }

    pub fn observe(&self, observer: Arc<dyn Observer>) {
        self.observers.write().unwrap().push(observer);
    }

    /// Runs `change` under the write lock and drops it *before* telling anyone, because every
    /// observer reads straight back. `change` says whether there is anything to tell.
    fn mutate(&self, change: impl FnOnce(&mut State) -> bool) -> bool {
        let changed = change(&mut self.state.write().unwrap());
        if changed {
            let observers = self.observers.read().unwrap().clone();
            observers.iter().for_each(|o| o.changed());
        }
        changed
    }

    fn load(&self, text: String) -> Result<(), ParseError> {
        let topology = text.parse()?;
        self.mutate(|s| {
            *s = State { saved: text.clone(), text, topology, undo: Vec::new(), redo: Vec::new() };
            true
        });
        Ok(())
    }

    /// Replaces the document. On an error the old one stays.
    pub fn open(&self, text: &str) -> Result<(), ParseError> {
        self.load(text.to_string())
    }

    /// Replaces the document with an empty one.
    pub fn create(&self, name: &str) -> Result<(), ParseError> {
        if !is_name(name) {
            return Err(ParseError(format!("name \"{name}\": use lowercase letters, digits and '-'")));
        }
        self.load(blank(name))
    }

    /// Exactly what Save writes.
    pub fn text(&self) -> String {
        self.state.read().unwrap().text.clone()
    }

    /// Call once the text is safely stored.
    pub fn mark_saved(&self) {
        self.mutate(|s| {
            let was_dirty = s.saved != s.text;
            s.saved = s.text.clone();
            was_dirty
        });
    }

    pub fn is_dirty(&self) -> bool {
        let s = self.state.read().unwrap();
        s.saved != s.text
    }

    pub fn apply(&self, change: &Edit) -> Result<(), ParseError> {
        self.apply_all(std::slice::from_ref(change))
    }

    /// Several edits that undo as one. If any is impossible, none happen.
    pub fn apply_all(&self, changes: &[Edit]) -> Result<(), ParseError> {
        let mut result = Ok(());
        self.mutate(|s| match changes.iter().try_fold(s.text.clone(), |t, c| edit::apply(&t, c)) {
            Ok(text) if text == s.text => false,
            Ok(text) => {
                s.topology = text.parse().expect("edits check their own result");
                s.undo.push(std::mem::replace(&mut s.text, text));
                s.redo.clear();
                true
            }
            Err(e) => {
                result = Err(e);
                false
            }
        });
        result
    }

    pub fn undo(&self) -> bool {
        self.mutate(|s| step(&mut s.undo, &mut s.redo, &mut s.text, &mut s.topology))
    }

    pub fn redo(&self) -> bool {
        self.mutate(|s| step(&mut s.redo, &mut s.undo, &mut s.text, &mut s.topology))
    }

    pub fn can_undo(&self) -> bool {
        !self.state.read().unwrap().undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.state.read().unwrap().redo.is_empty()
    }

    /// What is drawn: nodes, links and positions, whether or not they make sense yet.
    pub fn topology(&self) -> Topology {
        self.state.read().unwrap().topology.clone()
    }

    /// What it means: addresses, routes, files, and what is wrong.
    pub fn plan(&self) -> Plan {
        plan(&self.state.read().unwrap().topology)
    }

    pub fn session(&self) -> Session {
        let s = self.state.read().unwrap();
        Session { text: s.text.clone(), undo: s.undo.clone(), redo: s.redo.clone() }
    }

    /// Takes up a history, if it belongs to the text that is open.
    pub fn restore_session(&self, session: Session) {
        self.mutate(|s| {
            let ours = session.text == s.text;
            if ours {
                s.undo = session.undo;
                s.redo = session.redo;
            }
            ours
        });
    }
}

/// Moves one step from one stack to the other.
fn step(from: &mut Vec<String>, to: &mut Vec<String>, text: &mut String, topology: &mut Topology) -> bool {
    // A session file is only a file, so an entry that no longer parses ends the history
    // rather than the program.
    let Some((next, parsed)) = from.pop().and_then(|t| t.parse().ok().map(|p| (t, p))) else {
        return false;
    };
    to.push(std::mem::replace(text, next));
    *topology = parsed;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Position};
    use std::sync::Mutex;

    const DEMO: &str = include_str!("../../examples/demo.toml");

    fn demo() -> Arc<App> {
        let app = App::new();
        app.open(DEMO).unwrap();
        Arc::new(app)
    }

    fn add(name: &str) -> Edit {
        Edit::AddNode { node: name.into(), kind: Kind::Host }
    }

    #[test]
    fn an_untouched_file_comes_back_byte_for_byte() {
        for text in [DEMO, include_str!("../../examples/ospf.toml"), "name='x'#c\r\n\r\n"] {
            let app = App::new();
            app.open(text).unwrap();
            assert_eq!(app.text(), text);
            assert!(!app.is_dirty());
        }
    }

    #[test]
    fn undo_and_redo_restore_exact_text() {
        let app = demo();
        app.apply(&add("x")).unwrap();
        let edited = app.text();
        assert!(app.undo() && !app.undo());
        assert_eq!(app.text(), DEMO);
        assert!(app.redo() && !app.redo());
        assert_eq!(app.text(), edited);
        app.undo();
        app.apply(&add("y")).unwrap();
        assert!(!app.can_redo(), "a new edit ends the redo branch");
    }

    #[test]
    fn grouped_edits_undo_together_or_do_not_happen() {
        let app = demo();
        app.apply_all(&[add("x"), add("y")]).unwrap();
        app.undo();
        assert_eq!(app.text(), DEMO);
        assert!(app.apply_all(&[add("z"), add("pc1")]).is_err());
        assert_eq!(app.text(), DEMO);
    }

    #[test]
    fn dirty_means_different_from_what_was_saved() {
        let app = demo();
        app.apply(&add("x")).unwrap();
        assert!(app.is_dirty());
        app.undo();
        assert!(!app.is_dirty());
        app.redo();
        app.mark_saved();
        assert!(!app.is_dirty());
        app.undo();
        assert!(app.is_dirty());
    }

    #[test]
    fn a_failed_edit_or_open_changes_nothing() {
        let app = demo();
        assert!(app.apply(&add("pc1")).is_err());
        assert!(app.open("name = ").is_err());
        assert_eq!(app.text(), DEMO);
        assert!(!app.can_undo());
    }

    #[test]
    fn opening_forgets_the_history_and_new_needs_a_name() {
        let app = demo();
        app.apply(&add("x")).unwrap();
        app.open(DEMO).unwrap();
        assert!(!app.can_undo());
        assert!(app.create("Not Valid").is_err());
        app.create("fresh").unwrap();
        assert_eq!(app.topology().name, "fresh");
        app.apply(&add("a")).unwrap();
    }

    #[test]
    fn an_observer_may_read_back_without_deadlocking() {
        struct Reader(Arc<App>, Mutex<Vec<usize>>);
        impl Observer for Reader {
            fn changed(&self) {
                self.1.lock().unwrap().push(self.0.plan().nodes.len());
            }
        }
        let app = demo();
        let reader = Arc::new(Reader(app.clone(), Mutex::default()));
        app.observe(reader.clone());
        app.apply(&add("x")).unwrap();
        app.undo();
        app.undo(); // nothing left, so nothing to say
        assert!(app.apply(&add("pc1")).is_err());
        assert_eq!(*reader.1.lock().unwrap(), [4, 3]);
    }

    #[test]
    fn a_session_carries_undo_to_the_next_process() {
        let app = demo();
        app.apply(&Edit::Move { node: "r1".into(), to: Position { x: 1.0, y: 1.0 } }).unwrap();
        let next = App::new();
        next.open(&app.text()).unwrap();
        next.restore_session(app.session());
        assert!(next.undo());
        assert_eq!(next.text(), DEMO);
    }

    #[test]
    fn a_session_for_a_file_changed_by_hand_is_dropped() {
        let app = demo();
        app.apply(&add("x")).unwrap();
        let next = App::new();
        next.open(&format!("{}# by hand\n", app.text())).unwrap();
        next.restore_session(app.session());
        assert!(!next.can_undo(), "undo would silently revert the hand edit");
    }
}

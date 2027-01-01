// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs a plan on a container engine and reports what is really there.

pub mod capture;
pub mod engine;
pub mod lab;
pub mod path;
pub mod render;

pub use capture::Capture;
pub use engine::{CommandObserver, Engine, EngineError, Output, Record};
pub use lab::{
    Drift, Event, Foreign, Lab, Mend, Reach, Seen, SeenInterface, SeenNetwork, SeenNode, Watch, asking,
    closed, drift, leftovers, settles, to_recreate, unplugged,
};
pub use path::{Hop, Path};
pub use render::{Artifact, Flavor, Step, render};

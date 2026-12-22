// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs a plan on a container engine and reports what is really there.

pub mod render;

pub use render::{Artifact, Flavor, Step, render};

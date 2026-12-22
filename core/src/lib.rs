// SPDX-License-Identifier: GPL-3.0-or-later

//! Topology, addressing and planning. Pure: nothing here does I/O or knows an engine.

pub mod topology;

pub use topology::{
    Family, Kind, Link, LinkKind, Member, Node, ParseError, Position, Route, Routing, Topology,
};

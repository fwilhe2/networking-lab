// SPDX-License-Identifier: GPL-3.0-or-later

//! Topology, addressing and planning. Pure: nothing here does I/O or knows an engine.

pub mod app;
pub mod caddy;
pub mod command;
pub mod edit;
pub mod frr;
pub mod layout;
pub mod plan;
pub mod topology;

pub use app::{App, Observer, Session};
pub use command::{Command, Menu};
pub use edit::{Edit, LinkChange, NodeChange};
pub use plan::{
    Diagnostic, Level, Plan, PlanInterface, PlanNetwork, PlanNode, PlanRoute, Via, default_image, plan,
};
pub use topology::{
    Family, Kind, Link, LinkKind, Member, Node, ParseError, Position, Route, Routing, Topology,
};

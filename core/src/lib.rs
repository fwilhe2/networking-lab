// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Topology, addressing and planning. Pure: nothing here does I/O or knows an engine.

pub mod app;
pub mod caddy;
pub mod command;
pub mod connection;
pub mod control;
pub mod dnsmasq;
pub mod edit;
pub mod frr;
pub mod journey;
pub mod lan;
pub mod layout;
pub mod packet;
pub mod plan;
pub mod probe;
pub mod third_party;
pub mod topology;
pub mod web;

pub use app::{App, Observer, Session};
pub use command::{Command, Menu};
pub use connection::{Connection, connections};
pub use edit::{Edit, LinkChange, NodeChange};
pub use journey::{Frame, Hop, Journey, Traffic};
pub use packet::{Layer, Packet};
pub use plan::{
    Diagnostic, Level, Plan, PlanInterface, PlanNetwork, PlanNode, PlanRoute, Port, Via, default_image, plan,
};
pub use probe::Probe;
pub use topology::{
    Dhcp, Family, Kind, Link, LinkKind, Member, Node, ParseError, Position, Route, Routing, Topology,
};

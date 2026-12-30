// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Things to send that are worth watching, and the commands that send them.

use crate::topology::Family;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Ping,
    Page,
    Trace,
}

impl Probe {
    pub const ALL: [Probe; 3] = [Probe::Ping, Probe::Page, Probe::Trace];

    pub fn label(self) -> &'static str {
        match self {
            Probe::Ping => "Ping",
            Probe::Page => "Fetch a page",
            Probe::Trace => "Trace the route",
        }
    }

    /// Small on purpose: one of each packet, and an end even without an answer.
    pub fn command(self, to: &str, family: Family) -> Vec<String> {
        let version = if family == Family::V4 { "-4" } else { "-6" };
        let page = format!("http://{to}/");
        let words: &[&str] = match self {
            Probe::Ping => &["ping", version, "-c1", "-W2", to],
            Probe::Page => &["curl", version, "-sS", "-m5", &page],
            Probe::Trace => &["traceroute", version, "-n", "-q1", "-w1", "-m8", to],
        };
        words.iter().map(|w| w.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_goes_over_the_version_asked_for() {
        assert_eq!(Probe::Ping.command("srv", Family::V6).join(" "), "ping -6 -c1 -W2 srv");
        assert_eq!(Probe::Page.command("srv", Family::V4).join(" "), "curl -4 -sS -m5 http://srv/");
        assert!(Probe::ALL.iter().all(|p| p.command("srv", Family::V4).contains(&"-4".to_string())));
    }
}

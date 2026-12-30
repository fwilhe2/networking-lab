// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Things to send that are worth watching, and the commands that send them.

use crate::topology::Family;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Ping,
    Page,
    Page2,
    Page3,
    Compare,
    Trace,
}

impl Probe {
    pub const ALL: [Probe; 6] =
        [Probe::Ping, Probe::Page, Probe::Page2, Probe::Page3, Probe::Compare, Probe::Trace];

    pub fn label(self) -> &'static str {
        match self {
            Probe::Ping => "Ping",
            Probe::Page => "Fetch a page",
            Probe::Page2 => "Fetch a page, HTTP/2",
            Probe::Page3 => "Fetch a page, HTTP/3",
            Probe::Compare => "Compare HTTP/1.1, 2, 3",
            Probe::Trace => "Trace the route",
        }
    }

    /// Small on purpose: one of each packet, and an end even without an answer.
    pub fn command(self, to: &str, family: Family) -> Vec<String> {
        let version = if family == Family::V4 { "-4" } else { "-6" };
        let (page, safe) = (format!("http://{to}/"), format!("https://{to}/"));
        // All with encryption, as HTTP/3 knows no other way. `-k`: the certificate is the server's own.
        let each = "http1.1 http2-prior-knowledge http3-only";
        let compare = format!("for v in {each}; do curl {version} -sSk -m5 --$v {safe} || exit; done");
        let words: &[&str] = match self {
            Probe::Ping => &["ping", version, "-c1", "-W2", to],
            Probe::Page => &["curl", version, "-sS", "-m5", &page],
            // Without encryption, to see what is in it. Browsers never do that.
            Probe::Page2 => &["curl", version, "-sS", "-m5", "--http2-prior-knowledge", &page],
            Probe::Page3 => &["curl", version, "-sSk", "-m5", "--http3-only", &safe],
            Probe::Compare => &["sh", "-c", &compare],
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
        assert!(Probe::ALL.iter().all(|p| p.command("srv", Family::V4).join(" ").contains(" -4 ")));
    }
}

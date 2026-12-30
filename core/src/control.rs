// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! What devices tell each other so that the network works: who gets which address, who the
//! neighbours are, who is the router now, and which networks are where.
//!
//! Written from the public standards: RFC 2131 and 2132 (DHCP), 8415 (DHCPv6), 4861 (router
//! advertisements), 5798 (VRRP), 2453 and 2080 (RIP), and IEEE 802.1AB (LLDP).

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::topology::Family;
use crate::web::Says;

type Fields = Vec<(&'static str, String)>;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn v4(b: &[u8], at: usize) -> Option<Ipv4Addr> {
    u32_at(b, at).map(Ipv4Addr::from)
}

fn v6(b: &[u8], at: usize) -> Option<Ipv6Addr> {
    Some(Ipv6Addr::from(<[u8; 16]>::try_from(b.get(at..at + 16)?).ok()?))
}

fn all_v4(b: &[u8]) -> String {
    b.as_chunks::<4>().0.iter().map(|c| Ipv4Addr::from(*c).to_string()).collect::<Vec<_>>().join(", ")
}

fn mac(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_string()
}

pub fn dhcp(b: &[u8]) -> Option<Says> {
    if b.get(236..240)? != [99, 130, 83, 99] {
        return None;
    }
    let mut kind = 0;
    let mut fields: Fields = vec![("Transaction", format!("{:#010x}", u32_at(b, 4)?))];
    fields.push(("Client is", mac(&b[28..34])));
    let given = v4(b, 16)?;
    if !given.is_unspecified() {
        fields.push(("Address", given.to_string()));
    }
    let relay = v4(b, 24)?;
    if !relay.is_unspecified() {
        fields.push(("Passed on by", relay.to_string()));
    }
    let mut wants = None;
    let mut left = &b[240..];
    while let [code, length, rest @ ..] = left {
        if *code == 255 {
            break;
        }
        if *code == 0 {
            left = &left[1..];
            continue;
        }
        let Some((value, rest)) = rest.split_at_checked(usize::from(*length)) else { break };
        left = rest;
        match (code, value.len()) {
            (53, 1) => kind = value[0],
            (50, 4) => {
                wants = v4(value, 0);
                fields.push(("Would like", all_v4(value)));
            }
            (1, 4) => fields.push(("Subnet mask", all_v4(value))),
            (3, _) => fields.push(("Router", all_v4(value))),
            (6, _) => fields.push(("Name server", all_v4(value))),
            (12, _) => fields.push(("Name", text(value))),
            (15, _) => fields.push(("Domain", text(value))),
            (51, 4) => fields.push(("Lease", format!("{} s", u32_at(value, 0)?))),
            (54, 4) => fields.push(("Server", all_v4(value))),
            _ => {}
        }
    }
    let wanted = wants.or(v4(b, 12)).filter(|a| !a.is_unspecified());
    let wanted = wanted.map_or("the address".to_string(), |a| a.to_string());
    let (name, summary) = match kind {
        1 => ("DISCOVER", "Is anyone here who hands out addresses?".to_string()),
        2 => ("OFFER", format!("You could have {given}")),
        3 => ("REQUEST", format!("I would like {wanted}")),
        4 => ("DECLINE", format!("Someone else has {wanted}")),
        5 if given.is_unspecified() => ("ACK", "Here is what you asked".to_string()),
        5 => ("ACK", format!("{given} is yours")),
        6 => ("NAK", "You cannot have that address".to_string()),
        7 => ("RELEASE", format!("I no longer need {wanted}")),
        8 => ("INFORM", "I have an address. What else should I know?".to_string()),
        _ => return None,
    };
    fields.insert(0, ("Says", name.to_string()));
    Some(Says { title: format!("DHCP {name}"), summary, fields })
}

pub fn dhcp6(b: &[u8]) -> Option<Says> {
    let kind = *b.first()?;
    let mut fields: Fields = vec![("Transaction", format!("{:#08x}", u32_at(b, 0)? & 0x00ff_ffff))];
    let mut address = None;
    // The options, and those inside the one that holds an address.
    let mut left = vec![b.get(4..)?];
    while let Some(b) = left.pop() {
        let (Some(code), Some(length)) = (u16_at(b, 0), u16_at(b, 2)) else { continue };
        let Some((value, rest)) = b[4..].split_at_checked(usize::from(length)) else { continue };
        left.push(rest);
        match code {
            3 => left.extend(value.get(12..)),
            5 => {
                address = v6(value, 0);
                fields.extend(address.map(|a| ("Address", a.to_string())));
                fields.extend(u32_at(value, 20).map(|s| ("Lease", format!("{s} s"))));
            }
            13 if u16_at(value, 0).is_some_and(|c| c != 0) => fields.push(("Trouble", text(&value[2..]))),
            23 => {
                let all = value.as_chunks::<16>().0.iter();
                let all: Vec<_> = all.map(|c| Ipv6Addr::from(*c).to_string()).collect();
                fields.push(("Name server", all.join(", ")));
            }
            39 if value.len() > 2 => {
                let length = usize::from(value[1]);
                fields.extend(value.get(2..2 + length).map(|n| ("Name", text(n))));
            }
            _ => {}
        }
    }
    let which = address.map_or("an address".to_string(), |a| a.to_string());
    let (name, summary) = match kind {
        1 => ("SOLICIT", "Is anyone here who hands out addresses?".to_string()),
        2 => ("ADVERTISE", format!("You could have {which}")),
        3 => ("REQUEST", format!("I would like {which}")),
        4 => ("CONFIRM", format!("Am I still right to use {which}?")),
        5 | 6 => ("RENEW", format!("I would like to keep {which}")),
        7 => match address {
            Some(a) => ("REPLY", format!("{a} is yours")),
            None => ("REPLY", "Here is my answer".to_string()),
        },
        8 => ("RELEASE", format!("I no longer need {which}")),
        9 => ("DECLINE", format!("Someone else has {which}")),
        11 => ("INFORMATION-REQUEST", "I have an address. What else should I know?".to_string()),
        _ => return None,
    };
    fields.insert(0, ("Says", name.to_string()));
    Some(Says { title: format!("DHCPv6 {name}"), summary, fields })
}

/// A router's announcement, from its ICMPv6 type on.
pub fn router_advertisement(b: &[u8]) -> Option<Says> {
    let (flags, lifetime) = (*b.get(5)?, u16_at(b, 6)?);
    let mut fields: Fields = vec![
        ("Says", "I am a router".into()),
        ("Default router", if lifetime == 0 { "no".into() } else { format!("for {lifetime} s") }),
        ("Addresses by DHCPv6", if flags & 0x80 != 0 { "yes" } else { "no" }.into()),
    ];
    let mut networks = Vec::new();
    let mut left = b.get(16..).unwrap_or_default();
    while let [kind, eights, ..] = left {
        if *eights == 0 {
            break;
        }
        let Some((option, rest)) = left.split_at_checked(usize::from(*eights) * 8) else { break };
        left = rest;
        if *kind == 3 && option.len() == 32 {
            let net = format!("{}/{}", v6(option, 16)?, option[2]);
            let own = option[3] & 0x40 != 0;
            let how = if own { ", make an address in it yourself" } else { "" };
            fields.push(("Network", format!("{net}{how}")));
            networks.push(net);
        }
    }
    let summary = match networks.is_empty() {
        true => "I am a router".to_string(),
        false => format!("I am a router, and this is {}", networks.join(", ")),
    };
    Some(Says { title: "ICMPv6 I am a router".into(), summary, fields })
}

/// Which of several routers has the address that hosts send to.
pub fn vrrp(b: &[u8], family: Family) -> Option<Says> {
    let (version, group, priority, count) = (b.first()? >> 4, *b.get(1)?, *b.get(2)?, *b.get(3)?);
    let has: Vec<String> = (0..usize::from(count))
        .filter_map(|i| match family {
            Family::V4 => v4(b, 8 + 4 * i).map(|a| a.to_string()),
            Family::V6 => v6(b, 8 + 16 * i).map(|a| a.to_string()),
        })
        .collect();
    let has = has.join(", ");
    let (title, summary) = match priority {
        0 => ("VRRP I stop", format!("Someone else has to take {has}")),
        _ => ("VRRP I am the router", format!("I have {has}, with priority {priority}")),
    };
    let fields = vec![
        ("Version", version.to_string()),
        ("Group", group.to_string()),
        ("Priority", priority.to_string()),
        ("Shared address", has),
    ];
    Some(Says { title: title.into(), summary, fields })
}

pub fn rip(b: &[u8], family: Family) -> Option<Says> {
    let name = if family == Family::V4 { "RIP" } else { "RIPng" };
    let mut fields: Fields = vec![("Version", b.get(1)?.to_string())];
    let mut count = 0;
    for e in b.get(4..)?.as_chunks::<20>().0 {
        let (net, distance) = match family {
            Family::V4 if u16_at(e, 0) != Some(2) => continue,
            Family::V4 => (format!("{}/{}", v4(e, 4)?, u32_at(e, 8)?.leading_ones()), u32_at(e, 16)?),
            Family::V6 => (format!("{}/{}", v6(e, 0)?, e[18]), u32::from(e[19])),
        };
        count += 1;
        let far = if distance >= 16 { "out of reach".into() } else { format!("{distance} away") };
        fields.push(("Network", format!("{net}, {far}")));
    }
    let (says, summary) = match b[0] {
        1 => ("request", "Which networks do you know?".to_string()),
        2 => ("response", format!("I know the way to {count} networks")),
        _ => return None,
    };
    Some(Says { title: format!("{name} {says}"), summary, fields })
}

pub fn lldp(mut b: &[u8]) -> Option<Says> {
    let mut fields: Fields = Vec::new();
    let (mut name, mut port) = (None, None);
    while let Some(head) = u16_at(b, 0) {
        let (kind, length) = (head >> 9, usize::from(head & 0x1ff));
        let Some(value) = b.get(2..2 + length) else { break };
        b = &b[2 + length..];
        // An identifier says first what kind it is.
        let id = |mac_kind| match value {
            [k, rest @ ..] if *k == mac_kind && rest.len() == 6 => mac(rest),
            [_, rest @ ..] => text(rest),
            [] => String::new(),
        };
        match kind {
            0 => break,
            1 => fields.push(("Device", id(4))),
            2 => {
                port = Some(id(3));
                fields.push(("Port", id(3)));
            }
            3 => fields.extend(u16_at(value, 0).map(|s| ("True for", format!("{s} s")))),
            4 => fields.push(("Port is called", text(value))),
            5 => {
                name = Some(text(value));
                fields.push(("Name", text(value)));
            }
            6 => fields.push(("Runs", text(value))),
            _ => {}
        }
    }
    let port = port?;
    let summary = match name {
        Some(name) => format!("I am {name}, and this is my port {port}"),
        None => format!("This is my port {port}"),
    };
    Some(Says { title: "LLDP I am your neighbour".into(), summary, fields })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: String = text.split_whitespace().collect();
        (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap()).collect()
    }

    fn field<'a>(says: &'a Says, name: &str) -> &'a str {
        let found = says.fields.iter().find(|(n, _)| *n == name);
        &found.unwrap_or_else(|| panic!("no {name} in {says:?}")).1
    }

    /// `yours` and the options.
    fn dhcp_bytes(yours: &str, options: &str) -> Vec<u8> {
        let zeros = |n: usize| "00".repeat(n);
        let head = format!("02010600 12345678 00000000 00000000 {yours} 00000000 00000000 020000000001");
        hex(&format!("{head} {} 63825363 {options}", zeros(202)))
    }

    #[test]
    fn dhcp_in_four_steps() {
        let discover = dhcp(&dhcp_bytes("00000000", "350101 0c03706331 ff")).unwrap();
        assert_eq!((discover.title.as_str(), field(&discover, "Name")), ("DHCP DISCOVER", "pc1"));
        let offer = "350102 3304 00000258 0104 ffffff00 0304 0a000001 0608 0a00000108080808 ff";
        let offer = dhcp(&dhcp_bytes("0a000007", offer)).unwrap();
        assert_eq!(offer.summary, "You could have 10.0.0.7");
        assert_eq!(field(&offer, "Lease"), "600 s");
        assert_eq!(field(&offer, "Name server"), "10.0.0.1, 8.8.8.8");
        assert_eq!(field(&offer, "Client is"), "02:00:00:00:00:01");
        let request = dhcp(&dhcp_bytes("00000000", "350103 3204 0a000007 ff")).unwrap();
        assert_eq!(request.summary, "I would like 10.0.0.7");
        assert_eq!(dhcp(&dhcp_bytes("0a000007", "350105")).unwrap().summary, "10.0.0.7 is yours");
    }

    #[test]
    fn dhcpv6_finds_the_address_inside() {
        let address = "20010db8000000000000000000000007";
        let association =
            format!("0003 0028 00000001 00000000 00000000 0005 0018 {address} 00000100 00000258");
        let reply = dhcp6(&hex(&format!("07 abcdef 0001 0002 0001 {association}"))).unwrap();
        assert_eq!((reply.title.as_str(), reply.summary.as_str()), ("DHCPv6 REPLY", "2001:db8::7 is yours"));
        assert_eq!(field(&reply, "Lease"), "600 s");
        assert_eq!(field(&reply, "Transaction"), "0xabcdef");
        assert_eq!(dhcp6(&hex("01 000001")).unwrap().title, "DHCPv6 SOLICIT");
    }

    #[test]
    fn a_router_says_what_the_network_is() {
        let net = "0304 40c0 00000e10 00000e10 00000000 20010db8000000000000000000000000";
        let says = router_advertisement(&hex(&format!("86000000 40800708 00000000 00000000 {net}"))).unwrap();
        assert_eq!(says.summary, "I am a router, and this is 2001:db8::/64");
        assert_eq!(field(&says, "Addresses by DHCPv6"), "yes");
        assert!(field(&says, "Network").ends_with("make an address in it yourself"));
    }

    #[test]
    fn routers_say_who_answers_and_what_they_know() {
        let mine = vrrp(&hex("310ac801 00640000 0a0000fe"), Family::V4).unwrap();
        assert_eq!(mine.summary, "I have 10.0.0.254, with priority 200");
        assert_eq!(vrrp(&hex("310a0001 00640000 0a0000fe"), Family::V4).unwrap().title, "VRRP I stop");
        let six = vrrp(&hex("310ac801 00640000 fe800000000000000000000000000001"), Family::V6).unwrap();
        assert_eq!(field(&six, "Shared address"), "fe80::1");

        let one = |d: &str| format!("00020000 0a000100 ffffff00 00000000 {d}");
        let says =
            rip(&hex(&format!("02020000 {} {}", one("00000002"), one("00000010"))), Family::V4).unwrap();
        assert_eq!(says.summary, "I know the way to 2 networks");
        assert_eq!(says.fields[1].1, "10.0.1.0/24, 2 away");
        assert_eq!(says.fields[2].1, "10.0.1.0/24, out of reach");
        let six = rip(&hex("02010000 20010db8000000000000000000000000 0000 40 01"), Family::V6).unwrap();
        assert_eq!((six.title.as_str(), field(&six, "Network")), ("RIPng response", "2001:db8::/64, 1 away"));
    }

    #[test]
    fn a_neighbour_says_its_name_and_port() {
        let frame = "0207 04 020000000001 0405 05 65746830 0602 0078 0a03 737731 0000";
        let says = lldp(&hex(frame)).unwrap();
        assert_eq!(says.summary, "I am sw1, and this is my port eth0");
        assert_eq!(field(&says, "Device"), "02:00:00:00:00:01");
        assert_eq!(field(&says, "True for"), "120 s");
    }

    #[test]
    fn what_is_cut_off_does_no_harm() {
        let all = dhcp_bytes("0a000007", "350102 3304 00000258 ff");
        let six = hex("07 abcdef 0003 0028 00000001 00000000 00000000 0005 0018 20010db8");
        for n in 0..all.len() {
            dhcp(&all[..n]);
            let part = &all[n..];
            for f in Family::ALL {
                let _ = (vrrp(part, f), rip(part, f));
            }
            let _ = (lldp(part), dhcp6(part), router_advertisement(part), dhcp(part));
            dhcp6(&six[..n.min(six.len())]);
        }
    }
}

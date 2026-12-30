<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# Practise for a networking exam

For everyone who learns for the CCNA or an exam like it: what you can try here, on real protocols, and
what you cannot.

> This project is not affiliated with, sponsored by or endorsed by Cisco. "Cisco" and "CCNA" are its
> trademarks, and are used here only to say what the exam is called. Everything below was written for this
> project, from public standards and from trying it out. There are no exam questions here, and nobody who
> has seen some should add them. What the exam asks is on the [vendor's own pages][exam]; go by those.

[exam]: https://www.cisco.com/site/us/en/learn/training-certifications/certifications/enterprise/ccna/index.html

**The devices are Linux.** Switches are the kernel's bridge, routers run [FRR](https://frrouting.org).
What travels over the cables is the same as anywhere, and so is the reasoning when it does not. The
commands differ:

- In a router's shell (`vtysh`), `show ip route`, `show ip ospf neighbor`, `configure terminal` and the like
  look much as they do on other makers' routers.
- On a switch you type Linux commands. The [table below](#what-to-type-on-a-switch) says which.

So learn here *why*, and practise the exam's own spelling on what its vendor offers for that.

## What there is

| Topic | Try it in | Then |
|---|---|---|
| OSI layers, TCP and UDP, HTTP | any lab: `packets --layers` | [exercises](exercises.md) 15 and 16 |
| ARP, neighbour discovery, netmasks | `ring.toml` | exercises 4 and 5 |
| IPv4 and IPv6 side by side | `old-and-new.toml` | [IP versions](ip-versions.md) |
| Subnets of different sizes | your own | [A](#a-cut-a-network-into-subnets) |
| Switches, MAC address tables, VLANs, trunks | `vlans.toml` | [B](#b-the-wrong-vlan), [C](#c-two-ends-that-disagree) |
| A router with a leg in each VLAN | `vlans.toml` | [B](#b-the-wrong-vlan) |
| Spanning tree | `vlans.toml` | [D](#d-who-is-the-root) |
| Neighbours by LLDP | any lab | [E](#e-who-is-at-the-other-end) |
| Static, default and floating routes | `two-protocols.toml` | [F](#f-which-route-wins), exercises 3 and 11 |
| OSPF in one area | `ospf.toml`, `ring.toml` | exercises 6 to 10 |
| Administrative distance, RIP | `two-protocols.toml` | [F](#f-which-route-wins) |
| A gateway that may fail (VRRP) | `two-gateways.toml` | [G](#g-two-gateways) |
| DHCP and DNS | `dhcp.toml` | [H](#h-nobody-hands-out-addresses) |
| IPv6 addresses that hosts make themselves | `dhcp.toml` | [I](#i-an-address-from-a-mac-address) |
| Access lists, NAT | `firewall.toml`, `internet.toml` | [J](#j-the-order-of-rules), exercise 13 |

## What there is not

- **Wireless**, and everything about its controllers and security. There is no radio in a container.
- **Rapid spanning tree, and one tree per VLAN.** The kernel's bridge speaks the older 802.1D, so a change
  takes seconds instead of a moment. Which ports close, and why, is the same.
- **Bundled links** (LACP). Engines throw away the frames that negotiate them.
- **Protocols that only one maker has**, such as HSRP and CDP. VRRP and LLDP are the open standards for the
  same jobs.
- **Port security, DHCP snooping, ARP inspection, a DHCP relay.** Not built yet.
- **Managing devices**: SSH, SNMP, syslog, NTP, QoS, AAA, and controllers. You can start such a program
  in a node with `run`, but no lab does it for you.

## How to work

Take a copy, start it, and wait until everyone answers everyone:

```sh
cp examples/vlans.toml my.toml
networking-lab up my.toml
networking-lab check my.toml --wait 40
```

Predict first, and then look. When something breaks, find the reason with `ip`, `bridge`, `ping` and `vtysh`
before you ask `networking-lab path my.toml A B`, which often knows it. `networking-lab status my.toml` says
what differs from the file, and `up my.toml --recreate NODE` makes a node new. The window shows the same:
`scripts/run.sh gtk my.toml`.

## Tasks

### A. Cut a network into subnets

You have `10.50.0.0/24` and need networks for 100 hosts, 50 hosts, 20 hosts, and a cable between two
routers. Work it out on paper, from the largest to the smallest. Then draw it, with your subnets:

```sh
networking-lab new my.toml --name subnets
networking-lab add my.toml r1 --kind router
networking-lab add my.toml r2 --kind router
networking-lab set my.toml r1 --routing ospf
networking-lab set my.toml r2 --routing ospf
networking-lab add my.toml a
networking-lab add my.toml b
networking-lab add my.toml c
networking-lab connect my.toml r1 a --subnet 10.50.0.0/25
networking-lab connect my.toml r1 b --subnet ...
networking-lab connect my.toml r2 c --subnet ...
networking-lab connect my.toml r1 r2 --subnet ...
networking-lab plan my.toml
```

**Check:** `plan` refuses subnets that overlap, and one that does not start where its prefix says. Give
each host the last address of its subnet with `set-link --address`, and `up` and `check` have the last
word.

<details><summary>One answer</summary>

`10.50.0.0/25` (126 hosts), `10.50.0.128/26` (62), `10.50.0.192/27` (30), and `10.50.0.224/30` (2) for
the cable.

</details>

### B. The wrong VLAN

In `vlans.toml`, which nodes hear it when staff1 asks for staff2's MAC address? Decide, and then:

```sh
networking-lab packets my.toml staff1 sh -c "ip neigh flush all; ping -4 -c1 staff2"
networking-lab exec my.toml sw1 bridge fdb show br br0 dynamic
```

**Check:** everyone in VLAN 10 is asked, r1 included, and nobody in VLAN 20. The switch has learned who is
behind which port, in which VLAN. Now a colleague plugs staff2 into a port for guests:

```sh
networking-lab exec my.toml sw2 sh -c \
  "bridge vlan del dev eth2 vid 10; bridge vlan add dev eth2 vid 20 pvid untagged"
networking-lab exec my.toml staff1 ping -c1 -W1 staff2
networking-lab exec my.toml sw2 bridge vlan
```

**Check:** nothing arrives. staff2 has its cable and its address, and nothing on staff2 looks wrong.

**Why:** a host does not know which VLAN it is in. That is a matter between it and the switch, so look at
the switch. Mend it by swapping `10` and `20` in the first command.

### C. Two ends that disagree

First, let sw1 forget a VLAN on the cable between the switches:

```sh
networking-lab exec my.toml sw1 bridge vlan del dev eth1 vid 20
networking-lab path my.toml guest1 guest2
networking-lab path my.toml staff1 staff2
networking-lab exec my.toml sw1 bridge vlan add dev eth1 vid 20
```

**Check:** guests are cut off and staff are not, over the same cable. The spare cable does not help: the
spanning tree sees a cable that works, and knows nothing of VLANs.

Now let sw1 send VLAN 10 without a tag, as a native VLAN, and tell sw2 nothing:

```sh
networking-lab exec my.toml sw1 bridge vlan add dev eth1 vid 10 pvid untagged
networking-lab exec my.toml staff1 ping -c1 -W1 staff2
networking-lab path my.toml staff1 staff2
networking-lab exec my.toml sw1 sh -c "bridge vlan del dev eth1 vid 10; bridge vlan add dev eth1 vid 10"
```

**Check:** sw2 has no VLAN for frames without a tag there, and drops them. If it had another one, the frames
would end up in that VLAN, which is worse. **The two ends of a trunk have to agree** on the VLANs and on the
one without a tag.

### D. Who is the root?

```sh
networking-lab exec my.toml sw2 cat /sys/class/net/br0/bridge/root_id
networking-lab exec my.toml sw2 bridge link
```

**Check:** the root is sw1, with priority `1000` (4096 in hexadecimal) before its MAC address. One of sw2's
ports is `blocking`. Which switch will have the closed port if sw2 becomes the root?

```sh
networking-lab exec my.toml sw2 ip link set br0 type bridge priority 0
sleep 12
networking-lab exec my.toml sw1 bridge link
networking-lab exec my.toml sw2 ip link set br0 type bridge priority 32768
```

**Why:** the lowest priority wins, and all ports of the root stay open. Every other switch keeps the best
port towards the root and closes what would make a circle.

Count what a broken cable costs:

```sh
networking-lab exec my.toml staff1 ping -i0.5 -w18 staff2 &
sleep 3; networking-lab unplug my.toml uplink1; wait
networking-lab plug my.toml uplink1
```

**Check:** some seconds are lost. The spare port listens and learns before it opens, here 4 seconds each.
The standard's own timers make that 15.

### E. Who is at the other end?

LLDP lets devices introduce themselves to whoever is at the other end of a cable. Start it on both, in
`dhcp.toml` for example:

```sh
for n in r1 sw1; do
  networking-lab exec my.toml $n sh -c "lldpd; sleep 1
    lldpcli configure lldp agent-type nearest-customer-bridge
    lldpcli configure lldp tx-interval 2"
done
sleep 5
networking-lab exec my.toml r1 lldpcli show neighbors summary
networking-lab packets my.toml --all --layers r1 sleep 3
```

**Check:** r1 knows the name of the switch and the port it is plugged into. That is how you draw a network
that nobody has documented.

The `agent-type` is there because of the engine: its bridge is part of every cable and keeps the usual LLDP
frames to itself. This kind passes.

### F. Which route wins?

In `two-protocols.toml`, r1 knows three ways to say where web is. Before each command, say which route wins:

```sh
networking-lab exec my.toml r1 vtysh -c "show ip route 10.95.4.0/24"
networking-lab exec my.toml r1 vtysh -c "configure terminal" -c "ip route 10.95.4.0/24 10.95.13.2"
networking-lab exec my.toml r1 vtysh -c "show ip route 10.95.4.0/24"
```

**Check:** first OSPF with distance 110 wins over RIP with 120. Then the route written by hand wins over
both, with 1. The others stay in the list and wait.

Make it a *floating* route, which is only used when nothing better is left:

```sh
networking-lab exec my.toml r1 vtysh -c "configure terminal" \
  -c "no ip route 10.95.4.0/24 10.95.13.2" -c "ip route 10.95.4.0/24 10.95.13.2 200"
```

And now one with an even worse distance, but for a single address:

```sh
networking-lab exec my.toml r1 vtysh -c "configure terminal" -c "ip route 10.95.4.2/32 10.95.13.2 250"
networking-lab path my.toml pc web
```

**Check:** packets to web go through r3, in spite of the 250. IPv6 stays on the OSPF way.

**Why:** the distance decides between routes to the *same* network. Between networks, the longest prefix
always wins, whoever says it.

### G. Two gateways

In `two-gateways.toml`, pc sends to an address that neither router has for itself:

```sh
networking-lab exec my.toml r2 vtysh -c "show vrrp summary"
networking-lab exec my.toml pc ip neigh
networking-lab packets my.toml pc ping -4 -c1 web
```

**Check:** r1 leads, and the MAC address is `00:00:5e:00:01:0a`, whose last byte is the number of the
group. Look closely at the answer: it may come back through r2. Both routers know the way to pc, and r3 has
no reason to prefer the one that leads. That is called asymmetric routing. A firewall that remembers
connections would not like it.

Let a ping run, and pull r1's cable:

```sh
networking-lab exec my.toml pc ping -i0.5 -w15 web &
sleep 3; networking-lab unplug my.toml office r1; wait
networking-lab plug my.toml office r1
```

**Check:** r2 leads at once, and pc still sends to the same address. Yet you may lose nothing, or some
seconds. It depends on which way the answers took: r3 has to learn from OSPF that r1 no longer reaches pc.
**VRRP mends the way out, and not the way back.**

When r1 comes back it takes over again, because its priority is higher. Make r2 the better one instead, and
see who leads:

```sh
networking-lab exec my.toml r2 vtysh -c "configure terminal" -c "interface eth0" -c "vrrp 10 priority 250"
```

### H. Nobody hands out addresses

In `dhcp.toml`, watch a host get its address, which takes four messages:

```sh
networking-lab packets my.toml --layers pc1 sh -c "dhcpcd -k eth0; sleep 1; dhcpcd -q -w eth0"
networking-lab exec my.toml r1 cat /var/lib/misc/dnsmasq.leases
```

**Check:** DISCOVER goes to everyone, because pc1 knows nobody. OFFER, REQUEST and ACK follow. For IPv6
there is DHCPv6 *and* the router's announcement, for only that says where the way out is.

Now stop the server and ask again:

```sh
networking-lab exec my.toml r1 pkill dnsmasq
networking-lab exec my.toml pc1 sh -c "dhcpcd -k eth0; sleep 1; dhcpcd -q -b eth0; sleep 14"
networking-lab exec my.toml pc1 ip address show eth0
```

**Check:** pc1 has an address that starts with `169.254`. **When you see one of those, nobody answered.**
`networking-lab exec my.toml r1 dnsmasq` starts the server again, and in a while pc1 finds it.

### I. An address from a MAC address

Let r1 announce the IPv6 network and give out no addresses in it, and let pc1 build its own the
traditional way:

```sh
networking-lab exec my.toml r1 sh -c \
  "sed -i 's/:,static,/:,slaac,/' /etc/dnsmasq.conf; pkill dnsmasq; sleep 1; dnsmasq"
networking-lab exec my.toml pc1 sh -c \
  "sed -i 's/slaac private/slaac hwaddr/' /etc/dhcpcd.conf; dhcpcd -k eth0; sleep 1; dhcpcd -q -w eth0"
sleep 4
networking-lab exec my.toml pc1 ip address show eth0
```

**Check:** take the MAC address, put `ff:fe` in the middle, and flip the second-lowest bit of the first
byte. That is the second half of the address. (`02:17:…` becomes `17:…`.)

**Why:** 64 bits are enough for each device to have a number of its own, so nobody needs to keep a list. It
also makes a device easy to recognise wherever it goes, which is why the default is now `slaac private`: a
number that differs from network to network.

### J. The order of rules

In `firewall.toml`, pc may do what it likes. Forbid it, with a rule at the end:

```sh
networking-lab exec my.toml edge nft add rule inet filter forward ip saddr 10.93.1.2 drop
networking-lab exec my.toml pc curl -4sS -m2 http://site/
```

**Check:** it still works. Now at the beginning:

```sh
networking-lab exec my.toml edge nft insert rule inet filter forward ip saddr 10.93.1.2 drop
networking-lab exec my.toml pc curl -4sS -m2 http://site/
networking-lab exec my.toml pc curl -6sS -m2 http://site/
networking-lab exec my.toml edge nft list chain inet filter forward
networking-lab exec my.toml edge nft -f /etc/nftables.conf
```

**Check:** IPv4 is blocked, and IPv6 is not: the rule names an IPv4 address. The last command puts back the
rules from the file.

**Why:** the first rule that fits decides, and what fits none is dropped. A rule below one that already lets
everything through is never reached.

Then look at NAT. Who does site believe it is talking to?

```sh
networking-lab packets my.toml --layers pc curl -4sS http://site/
networking-lab exec my.toml edge conntrack -L
```

**Check:** the sender's address changes on the way through edge, and back on the way home. `conntrack` lists
both versions of each connection, which is all the magic there is.

## What to type on a switch

| To see or do | Here, on a switch |
|---|---|
| Which device is behind which port | `bridge fdb show br br0 dynamic` |
| Ports and their VLANs | `bridge vlan` |
| Ports and what spanning tree makes of them | `bridge link` |
| A port for one VLAN | `bridge vlan add dev eth2 vid 10 pvid untagged` |
| Let a trunk carry a VLAN | `bridge vlan add dev eth1 vid 20` |
| Its priority | `ip link set br0 type bridge priority 4096` |

To keep it, put it in the topology: `networking-lab set-link my.toml LINK --vlan 10`, `--vlans 10,20`, or
`networking-lab set my.toml sw1 --priority 4096`.

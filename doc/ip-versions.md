<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# How networks mix IPv4 and IPv6

A guide with labs. Every output below was copied from a real run. It assumes you know what a
subnet and a default route are.

The idea to hold on to: **IPv4 and IPv6 are two separate networks that happen to share cables.**
They have separate addresses, separate routing tables and separate routing protocols, and
neither can talk to the other. "Mixing" them always means one of three things:

| Approach | Where you meet it | Lab |
|---|---|---|
| **Dual-stack**: run both everywhere | homes, offices, most servers | `demo`, `ospf` |
| **IPv6-only edge**: clients have only IPv6, something translates for the rest | mobile networks, some large offices | `old-and-new` shows the problem |
| **IPv6-only core**: IPv4 rides across a network that has none | data centres, carriers | `ipv6-core` |

Start any of them with `networking-lab up examples/NAME.toml`, and remove it with
`networking-lab down examples/NAME.toml`.

## 1. Dual-stack: two networks on one cable

```
$ networking-lab exec examples/demo.toml pc1 ip -br addr
eth0@if4         UP             10.0.1.2/24 2001:db8:1::2/64 fe80::b409:41ff:fed1:22c0/64
```

One interface has three addresses:

- `10.0.1.2/24` is IPv4.
- `2001:db8:1::2/64` is a global IPv6 address. (`2001:db8::/32` is reserved for documentation, so
  it is safe in a lab.) Subnets are nearly always `/64`, even between two routers. Nobody counts
  addresses in IPv6; you count subnets.
- `fe80::…` is **link-local**. Every IPv6 interface makes one for itself, and it works only on this
  cable. It is not a leftover: routers use it to talk to each other, as section 3 shows.

There are two routing tables, and `ip route` shows only the first:

```
$ ip route
default via 10.0.1.1 dev eth0
10.0.1.0/24 dev eth0 proto kernel scope link src 10.0.1.2
$ ip -6 route
2001:db8:1::/64 dev eth0 proto kernel metric 256 pref medium
fe80::/64 dev eth0 proto kernel metric 256 pref medium
default via 2001:db8:1::1 dev eth0 metric 1024 pref medium
```

### Finding a neighbour

Before a packet goes out, its sender needs the neighbour's MAC address. The two versions ask in
different ways. Run `tcpdump -ni eth0 'arp or icmp6'` on `pc1`, and ping `r1` over each:

```
ARP, Request who-has 10.0.1.1 tell 10.0.1.2
ARP, Reply 10.0.1.1 is-at 82:39:d1:24:af:af
IP6 2001:db8:1::2 > ff02::1:ff00:1: ICMP6, neighbor solicitation, who has 2001:db8:1::1
IP6 2001:db8:1::1 > 2001:db8:1::2: ICMP6, neighbor advertisement, tgt is 2001:db8:1::1
```

ARP shouts to everyone. IPv6 has no broadcast: it asks a multicast group that, in practice, only the
owner has joined. And it asks with ICMPv6. That is why **a firewall that blocks all ICMPv6 breaks
IPv6 completely**, while blocking ICMP on IPv4 merely annoys people.

### Which one gets used?

When a name has addresses of both kinds, the client's resolver sorts them, and the program tries
them in order. Every node of a lab has the others in its `/etc/hosts`, under both:

```
$ getent ahosts pc2
2001:db8:2::2   STREAM pc2
10.0.2.2        STREAM
```

IPv6 comes first. Turning on IPv6 therefore moves traffic to it at once, without anyone
choosing to. Browsers go further and race the two, giving IPv6 a small head start ("Happy
Eyeballs", RFC 8305).

A trap: IPv6 has private addresses too, `fd00::/8`. The standard (RFC 6724) ranks them *below*
IPv4, so a dual-stack network numbered with them would mostly use IPv4. But not every system
follows it: the Debian image here still puts them first. Check with `getent ahosts` rather than
assume.

## 2. Old and new on the same office network

`old` speaks only IPv4, `new` only IPv6, and `web` both:

```
$ networking-lab check examples/old-and-new.toml
FROM \ TO  old  new  r1   web
old             · ·  4 ·  4 ·
new        · ·       · 6  · 6
r1         4 ·  · 6       4 6
web        4 ·  · 6  4 6
```

Both reach `web`. They cannot reach each other although they are on the same switch, because they
have no protocol in common. No route fixes that:

```
$ networking-lab exec examples/old-and-new.toml old ping 2001:db8:702::2
ping: connect: Network is unreachable
```

This is why the order of a migration matters. **Servers become dual-stack first**, and only then
can clients drop IPv4.

And for servers that never move? Someone has to translate. In an IPv6-only mobile network, the
DNS server invents an IPv6 address with the IPv4 one inside it (**DNS64**), and a gateway turns
packets for it into IPv4 (**NAT64**). Programs that insist on IPv4 addresses get a small
translator on the phone itself (**464XLAT**). These labs do not include a translator yet.

## 3. Routing: two protocols, and how that goes wrong

The routers in `examples/ospf.toml` find routes by themselves with OSPF. That is two protocols, not
one: OSPFv2 for IPv4 and OSPFv3 for IPv6, each with its own neighbours and its own database.

```
$ networking-lab exec examples/ospf.toml r1 vtysh -c 'show ip route ospf' -c 'show ipv6 route ospf6'
O>* 10.30.3.0/24 [110/30] via 10.30.12.2, eth1
O>* 2001:db8:303::/64 [110/30] via fe80::9c8a:5ff:fed6:28a6, eth1
```

Look at the second next hop: it is link-local. IPv6 routers find each other by those addresses, so
the links between routers would work with no global addresses at all.

Now break one of the two. On `r2`, turn off OSPFv3 towards `r3`:

```
$ networking-lab exec examples/ospf.toml r2 vtysh -c 'conf t' -c 'interface eth1' -c 'no ipv6 ospf6 area 0'
```

Ten seconds later:

```
$ networking-lab check examples/ospf.toml --wait 0
FROM \ TO  pc1  pc2  r1   r2   r3   srv
pc1             4 6  4 6  4 6  4 x  4 x
pc2        4 6       4 6  4 6  4 x  4 x
```

This is the classic dual-stack fault. IPv4 is fine, so a quick ping says all is well, and browsers
fall back to IPv4 and hide it. Other programs pause for seconds on each connection. **In a dual-stack
network, monitor each version separately.** Every firewall rule and access list exists twice as
well; forgetting the IPv6 half leaves a door open.

`networking-lab up examples/ospf.toml --recreate r2` puts it right.

## 4. An IPv6-only core that carries IPv4

Running two of everything is work, so large networks drop IPv4 from the middle.
In `examples/ipv6-core.toml`, the link between `r1` and `r2` has no IPv4 address:

```
$ networking-lab exec examples/ipv6-core.toml r1 ip -br addr show eth1
eth1@if17        UP             2001:db8:40f::1/64 fe80::c043:7ff:fea4:b0b2/64
$ networking-lab exec examples/ipv6-core.toml r1 ip route
10.40.1.0/24 dev eth0 proto kernel scope link src 10.40.1.1
10.40.2.0/24 via inet6 2001:db8:40f::2 dev eth1
```

An IPv4 route with an IPv6 next hop. It looks illegal, and works because of what a next hop is
for: it only answers "which MAC address do I send this to?" and never appears in the packet. The
packet on that cable is still plain IPv4, with nothing wrapped around it:

```
$ networking-lab exec examples/ipv6-core.toml pc1 traceroute -n 10.40.2.2
 1  10.40.1.1  0.072 ms
 2  10.40.2.1  0.142 ms
 3  10.40.2.2  0.057 ms
```

Here the routes are written by hand. Data centres have BGP hand them out (RFC 8950, often called
"BGP unnumbered"), which saves an IPv4 subnet on every one of thousands of links.

## 5. Things to try

[The exercises](exercises.md) go step by step. These are for exploring:

- **Router advertisements.** Outside a lab, hosts seldom have IPv6 routes written by hand: routers
  announce themselves. Turn it on, wait a few seconds, and look at `ip -6 route` on `pc1`:

  ```
  $ networking-lab exec examples/demo.toml r1 vtysh -c 'conf t' -c 'interface eth0' \
        -c 'no ipv6 nd suppress-ra' -c 'ipv6 nd ra-interval 3' -c 'ipv6 nd prefix 2001:db8:1::/64'
  $ networking-lab exec examples/demo.toml pc1 ip -6 route
  default via fe80::8039:d1ff:fe24:afaf dev eth0 proto ra metric 1024 expires 7sec
  ```

  `proto ra` means "a router told me". `rdisc6 -1 eth0` asks for an announcement and prints all of
  it. Hosts normally also make themselves an address from the announced prefix (SLAAC). Podman
  switches that off inside containers, so you will see only the route there.
- **Translate at the edge.** `examples/internet.toml` has a router that hides the lab behind its own
  address. Look at it with `nft list ruleset` on `edge`.
- **Make a link IPv6-only.** Copy `demo.toml` and run
  `networking-lab set-link my.toml pc1-r1 --subnet 2001:db8:1::/64`. What does `check` say, and which
  route would bring IPv4 back to `pc1`? (There is none. Why?)

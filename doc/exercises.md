<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: CC-BY-4.0
-->

# Exercises

Things to break and mend, from easy to hard. All but the last two use this network, `examples/ring.toml`:

```
              r2
             /  \
 pc1 ───── r1 ── r3 ───── srv
```

| Link | IPv4 | IPv6 |
|---|---|---|
| pc1–r1 | `10.80.1.0/24`: pc1 is `.2`, r1 is `.1` | `2001:db8:801::/64`: `::2`, `::1` |
| r1–r2 | `10.80.12.0/24`: `.1`, `.2` | `2001:db8:812::/64` |
| r2–r3 | `10.80.23.0/24`: `.1`, `.2` | `2001:db8:823::/64` |
| r1–r3 | `10.80.13.0/24`: `.1`, `.2` | `2001:db8:813::/64` |
| r3–srv | `10.80.3.0/24`: r3 is `.1`, srv is `.2` | `2001:db8:803::/64`: `::1`, `::2` |

Work on a copy, and wait until everyone answers everyone. The routers take a few seconds more to settle on
the shortest ways:

```sh
cp examples/ring.toml my.toml
networking-lab up my.toml
networking-lab check my.toml --wait 40
sleep 10
```

- **Every command here was run before it was written down.** If one behaves differently, that is worth
  a look.
- **In the window** it goes just as well: `scripts/run.sh gtk my.toml`. Double-click a node for a
  terminal, press P on one and click another for the path between them, and select a cable to unplug it.
- **Nothing you do inside a node is kept** when it is made again. To undo an experiment, make the node
  again with `networking-lab up my.toml --recreate r1`, or the whole lab by naming no node.
- **`exec NODE` opens a terminal**: `bash` on a host, `vtysh` on a router. `exec r1 bash` gives a shell
  there. The commands below run one thing and return.

New to IPv6? [How networks mix IPv4 and IPv6](ip-versions.md) comes first.

## Look around

### 1. Count the routers without traceroute

```sh
networking-lab exec my.toml pc1 ping -c1 -t1 -W2 10.80.3.2
networking-lab exec my.toml pc1 ping -c1 -t2 -W2 2001:db8:803::2
networking-lab exec my.toml pc1 ping -c1 -t3 -W2 2001:db8:803::2
```

**Check:** the first two come back with "Time to live exceeded" and "Hop limit". Each names the router
that says so. The third arrives.

**Why:** every router takes one off a number in the packet and throws it away at zero. IPv4 calls the
number TTL, IPv6 hop limit. `traceroute` is nothing but this trick, repeated, and `networking-lab path
my.toml pc1 srv` is `traceroute` with names.

### 2. Ask three nodes the same question

```sh
networking-lab exec my.toml pc1 ip route
networking-lab exec my.toml r1 vtysh -c 'show ip route'
networking-lab exec my.toml r1 vtysh -c 'show ipv6 route ospf6'
```

**Check:** pc1 knows two things: its own cable, and that everything else goes to r1. r1 knows every subnet.
Those it learned from its neighbours are marked `O>*`.

**Why:** a host does not take part in routing. It hopes that r1 knows better. Look at the next hops of the
IPv6 routes, too: they are link-local, `fe80::…`.

### 3. "Unreachable" is not silence

Take the way out from pc1, then the way back from srv:

```sh
networking-lab exec my.toml pc1 ip route del default
networking-lab exec my.toml pc1 ping -c1 -W2 10.80.3.2
networking-lab exec my.toml pc1 ip route add default via 10.80.1.1

networking-lab exec my.toml srv ip route del default
networking-lab exec my.toml pc1 ping -c1 -W2 10.80.3.2
networking-lab path my.toml pc1 srv
networking-lab exec my.toml srv ip route add default via 10.80.3.1
```

**Check:** the first ping fails at once with "Network is unreachable". The second waits and hears nothing.
`path` knows why: `srv has no route back to 10.80.1.2`. IPv6 works all along.

**Why:** "unreachable" is what pc1 tells itself; no packet was sent. In the second case the packet
*arrived*, and the answer had nowhere to go. From where you sit that looks the same as a packet lost on
the way there. **When something is silent, look at both ends.**

## One cable

### 4. Who has this address?

```sh
networking-lab exec my.toml pc1 ip neigh flush dev eth0
networking-lab exec my.toml pc1 ping -c1 10.80.3.2
networking-lab exec my.toml pc1 ping -c1 2001:db8:803::2
networking-lab exec my.toml pc1 ip neigh
```

**Check:** r1 is in the list, over both versions and with the same MAC address. srv is not, though you
just talked to it.

**Why:** a cable knows only MAC addresses, so pc1 asks for one before it sends: with ARP for IPv4, with
neighbour discovery for IPv6. It only ever asks for whoever is next, and that is r1.

### 5. The wrong netmask

Tell pc1 that its network is a `/16`, so that srv seems to be on the same cable:

```sh
networking-lab exec my.toml pc1 ip addr replace 10.80.1.2/16 dev eth0
networking-lab exec my.toml pc1 ip addr del 10.80.1.2/24 dev eth0
networking-lab exec my.toml pc1 ping -c1 -W2 10.80.3.2
networking-lab exec my.toml pc1 ip neigh
networking-lab path my.toml pc1 srv
```

**Check:** the ping is silent, and the neighbour list says `10.80.3.2 dev eth0 INCOMPLETE`,
or `FAILED` a moment later.

**Why:** pc1 does not send this to a router at all. It calls for srv's MAC address on a cable srv is not on.
It looks like a broken cable, and is one wrong number. That line in the list is how you recognise it.

```sh
networking-lab exec my.toml pc1 ip addr add 10.80.1.2/24 dev eth0
networking-lab exec my.toml pc1 ip addr del 10.80.1.2/16 dev eth0
networking-lab exec my.toml pc1 ip route replace default via 10.80.1.1
networking-lab status my.toml
```

`status` ends with "Matches the topology" when all is as it was.

## Routers that talk to each other

### 6. Meet the neighbours

```sh
networking-lab exec my.toml r1 vtysh -c 'show ip ospf neighbor' -c 'show ipv6 ospf6 neighbor'
networking-lab files my.toml r1 /etc/frr/frr.conf
```

**Check:** r1 has two neighbours, twice: once in the protocol for IPv4, once in the one for IPv6. All are
`Full`, and their dead time counts down from 8 seconds and starts over every 2.

**Why:** `Full` means that two routers hold the same map of the network. Any other state that stays is a
problem, and its name says how far they got. The second command shows the configuration that did this.

### 7. Pull the cable they use

```sh
networking-lab path my.toml pc1 srv
networking-lab unplug my.toml r1-r3
networking-lab path my.toml pc1 srv
networking-lab status my.toml
```

**Check:** the way was `r1`, `r3`, and now it is `r1`, `r2`, `r3`. In the window, keep the path open while
you pull: the line moves.

**Why:** this is what a routing protocol is for. Both routers saw their interface go down and told the
others at once. Nobody had to notice.

Now pull the second one as well, and see what `path` says. Then put both back:

```sh
networking-lab unplug my.toml r1-r2
networking-lab path my.toml pc1 srv
networking-lab plug my.toml r1-r2
networking-lab plug my.toml r1-r3
networking-lab check my.toml --wait 40
```

### 8. The cable that fails silently

A cable can break without any light going out. Let r3 stay plugged in and hear nothing from r1:

```sh
networking-lab exec my.toml r3 nft 'add table inet deaf; add chain inet deaf in { type filter hook prerouting priority -300; }; add rule inet deaf in iifname "eth1" drop'
networking-lab exec my.toml pc1 ping -c12 -W1 10.80.3.2
networking-lab exec my.toml r3 vtysh -c 'show ip ospf neighbor'
networking-lab exec my.toml r3 nft delete table inet deaf
sleep 10
```

**Check:** the first pings are lost, then they come through again, after about 8 seconds. Count the gap in
`icmp_seq`. r3 has lost r1 as a neighbour.

**Why:** compare this with exercise 7. Here nobody *sees* anything. r3 only stops hearing r1's hello, and
gives up after the dead time. These labs use 8 seconds; the usual default is 40. That is why real networks
add faster ways to notice, BFD for one.

### 9. Send them the other way, with nothing broken

```sh
networking-lab exec my.toml r1 vtysh -c 'conf t' -c 'interface eth2' -c 'ip ospf cost 100'
networking-lab exec my.toml r1 vtysh -c 'show ip route 10.80.3.0/24'
networking-lab path my.toml pc1 srv
networking-lab path my.toml srv pc1
```

**Check:** IPv4 now goes through r2, and IPv6 still goes straight. And the way back, from srv to pc1, goes
straight over both. (If the first answer still shows the old way, ask again: it takes a second.)

**Why:** OSPF adds up costs, 10 for each cable here, and takes the cheapest sum. Two things surprise people.
The cost counts only for the router that has it, so **the way there and the way back can differ**. And it was
set for one IP version only, because the two are routed by separate protocols.

Which command moves IPv6? (`ipv6 ospf6 cost 100`.) And which one makes the way back the same? Take it back:

```sh
networking-lab exec my.toml r1 vtysh -c 'conf t' -c 'interface eth2' -c 'no ip ospf cost'
```

### 10. A subnet nobody hears of

```sh
networking-lab exec my.toml r3 vtysh -c 'conf t' -c 'interface eth2' -c 'no ip ospf area 0'
networking-lab exec my.toml r1 vtysh -c 'show ip route ospf'
networking-lab path my.toml pc1 srv
networking-lab exec my.toml r3 vtysh -c 'conf t' -c 'interface eth2' -c 'ip ospf area 0'
```

**Check:** `10.80.3.0/24` is missing on r1, and IPv4 ends there. All neighbours are still `Full`, and IPv6
still works.

**Why:** a router only tells the others about interfaces it was told to include. This is a common mistake
after adding a subnet, and every neighbour looks healthy.

### 11. Do it by hand

Turn OSPF off and write the routes yourself. This changes the drawing, so the lab is made again:

```sh
networking-lab set my.toml r1 --routing static
networking-lab set my.toml r2 --routing static
networking-lab set my.toml r3 --routing static
networking-lab up my.toml --recreate --yes
networking-lab path my.toml pc1 srv
```

r1 has no route to srv's network. Give it one for each version, and look again:

```sh
networking-lab set my.toml r1 --route '10.80.3.0/24 via 10.80.13.2' --route '2001:db8:803::/64 via 2001:db8:813::2'
networking-lab up my.toml --recreate r1 --yes
networking-lab path my.toml pc1 srv
```

**Check:** it still does not work, and the reason has moved: r3 has no route *back*. Everyone forgets that
one once.

```sh
networking-lab set my.toml r3 --route '10.80.1.0/24 via 10.80.13.1' --route '2001:db8:801::/64 via 2001:db8:813::1'
networking-lab up my.toml --recreate r3 --yes
networking-lab path my.toml pc1 srv
```

Now pull the cable of exercise 7 again:

```sh
networking-lab unplug my.toml r1-r3
networking-lab path my.toml pc1 srv
networking-lab plug my.toml r1-r3
```

**Why:** four routes for one pair of networks, and none of them knows that r2 exists. Imagine twenty
routers. Then go back to OSPF by starting from a fresh copy:

```sh
networking-lab down my.toml --yes
cp examples/ring.toml my.toml
networking-lab up my.toml
networking-lab check my.toml --wait 40
```

## Something to talk to

### 12. Refused, or silent?

srv runs a web server on port 80. Ask it for its page, and then knock where nobody listens. After that start a
second server on srv that says hello, and knock there too:

```sh
networking-lab exec my.toml pc1 curl -sS http://srv/
networking-lab exec my.toml pc1 nc -zv -w2 10.80.3.2 81
networking-lab exec my.toml srv bash -c 'setsid nc -lk 8080 <<< hello > /dev/null 2>&1 &'
networking-lab exec my.toml pc1 nc -zv -w2 10.80.3.2 8080
networking-lab exec my.toml pc1 nc -zv -w2 2001:db8:803::2 8080
networking-lab exec my.toml srv ss -tln
```

**Check:** port 81 is refused. Port 8080 is open, and over IPv6 it is refused.

**Why:** "refused" is good news. The packet arrived, and srv itself said that nobody listens there. The second
refusal is the trap: `ss` shows the new server on `0.0.0.0:8080`, which means IPv4 only. The web server is on
`*:80`, which means both. A server has to be told so, and many are not. (On docker there is one more line, for
`127.0.0.11`. That is docker's own name server.)

### 13. The firewall that forgot half

Let r3 drop connections to the web server, the way it is often written:

```sh
networking-lab exec my.toml r3 nft 'add table ip fw; add chain ip fw f { type filter hook forward priority 0; }; add rule ip fw f tcp dport 80 drop'
networking-lab exec my.toml pc1 curl -4 -sS -m3 http://srv/
networking-lab exec my.toml pc1 curl -6 -sS -m3 http://srv/
networking-lab path my.toml pc1 srv
networking-lab packets my.toml pc1 curl -4 -sS -m3 http://srv/
networking-lab exec my.toml r3 nft delete table ip fw
```

**Check:** IPv4 times out, IPv6 gets the page, and `path` finds nothing wrong. `packets` shows where it ends:
`TCP SYN` goes out again and again, and never leaves r3.

**Why:** three lessons. A timeout, unlike "refused", smells of a firewall. `table ip` means IPv4 only, and
the other door is open; `table inet` covers both. And a path is tested with other packets than your program
sends, so **a good path does not prove that a connection works**.

### 14. The name that leads nowhere

Every node knows the others by name, from `/etc/hosts`. Give srv a wrong IPv6 address there, as if someone had
renumbered it and forgotten the name:

```sh
networking-lab exec my.toml pc1 bash -c 'sed "s/2001:db8:803::2 srv/2001:db8:803::99 srv/" /etc/hosts > /tmp/h; cat /tmp/h > /etc/hosts'
networking-lab exec my.toml pc1 getent ahosts srv
networking-lab exec my.toml pc1 ping -c1 -W5 srv
networking-lab exec my.toml pc1 curl -sS http://srv/
networking-lab packets my.toml pc1 curl -sS http://srv/
networking-lab status my.toml
networking-lab up my.toml
networking-lab exec my.toml pc1 ping -c1 srv
```

**Check:** `ping` fails, while `curl` gets the page. `status` has noticed, and `up` puts the name right.

**Why:** the network is fine and the name is not. `ping` takes the first address, which is the IPv6 one, and
stays with it. `curl` starts with IPv6 too, and when nothing comes back within a fifth of a second it tries
IPv4 as well. In `packets` you see both. Browsers do the same, which is why broken IPv6 so often shows as "a bit
slow" and not as "broken".

### 15. One packet, three cables

```sh
networking-lab packets my.toml --layers pc1 ping -4 -c1 srv
```

**Check:** which values differ from cable to cable, and which never do? What did r1 and r3 not touch at all?

**Why:** the MAC addresses are only good for one cable, so every router writes new ones. The IP addresses are
for the whole way and stay. The TTL goes down by one at each router, so that a packet cannot go round for ever.
Everything above is none of a router's business. That is what the layers are: each has its own reach. In the
window, press W and send it from there.

### 16. The same page, three times

```sh
networking-lab packets my.toml pc1 curl -4 -sSk --http1.1 https://srv/
networking-lab packets my.toml pc1 curl -4 -sSk --http2-prior-knowledge https://srv/
networking-lab packets my.toml pc1 curl -4 -sSk --http3-only https://srv/
networking-lab packets my.toml --layers pc1 curl -4 -sS --http2-prior-knowledge http://srv/
```

**Check:** the last lines name the connection. Which one has no TCP at all? How many round trips pass before
curl can ask for the page?

**Why:** TCP greets first, and then TLS greets again: two round trips. HTTP/3 uses QUIC, which does both at once
over UDP. In a lab a round trip takes microseconds, so nobody notices. Over an ocean it is a tenth of a second
each. HTTP/2 looks like HTTP/1.1 from outside, because the difference is within: one connection carries many
requests at once, in numbered streams. The last command leaves the encryption out, so that you see the frames.
The very first encrypted page takes longer, as srv makes its certificate then. `-k` accepts it, though nobody vouches
for it. In the window, press W and choose "Compare HTTP/1.1, 2, 3".

## A whole company

### 17. The cable that goes round the firewall

`examples/company.toml` has an office, a room with servers, and a web server for the whole world, which is in a
network of its own. All of them meet at edge, which decides who may talk to whom. Suppose somebody has broken
into web, and tries the company's wiki from there:

```sh
cp examples/company.toml company.toml
networking-lab up company.toml
networking-lab exec company.toml web curl -4 -sS -m2 http://wiki/
networking-lab exec company.toml web curl -6 -sS -m2 http://wiki/
networking-lab path company.toml web wiki
```

Nothing comes back. Now web needs something from the wiki, and somebody in a hurry plugs in a second cable, into
the servers' VLAN. Two nodes get a new interface, so both are made again. The switch then takes up to half a
minute before it forwards:

```sh
networking-lab connect company.toml web sw1 --vlan 20
networking-lab up company.toml --recreate sw1 web --yes
sleep 30
networking-lab exec company.toml web curl -4 -sS -m2 http://wiki/
networking-lab exec company.toml web curl -6 -sS -m2 http://wiki/
networking-lab path company.toml web wiki
networking-lab exec company.toml web curl -4 -sS -m2 http://pc1/
networking-lab exec company.toml site curl -6 -sS http://web/
networking-lab down company.toml --yes
```

**Check:** web gets the page, over IPv4 and IPv6. `path` went by way of edge and ended there. Now it goes by way
of sw1, and edge is not in it. The office is still out of reach, and the world still sees web's page.

**Why:** nobody touched a rule, and every rule still holds. But **a firewall only judges what passes through it**,
and two nodes in one VLAN talk to each other directly. Nothing looks broken either, so nobody will come looking.
That is why a server the world can reach has one cable, and why a drawing of the network is worth keeping true.

## Two sites and a provider

### 18. What the provider sees

`examples/two-sites.toml` joins two sites of a company. The provider between them, isp, knows nothing of their
networks, so gw1 and gw2 talk through a tunnel. Ask for a page on the other site, and look at it from three sides:

```sh
cp examples/two-sites.toml sites.toml
networking-lab up sites.toml
sleep 20
networking-lab path sites.toml pc web
networking-lab packets sites.toml pc curl -4 -sS http://web/
networking-lab exec sites.toml isp ip route
```

**Check:** `path` never mentions isp, while in `packets` every packet passes it, as `GRE`. In isp's routes there
is no network of either site.

Now be the provider, and listen while pc asks once more:

```sh
networking-lab exec sites.toml isp tcpdump -c 20 -lnAi eth0 proto gre > heard.txt &
sleep 2
networking-lab exec sites.toml pc curl -4 -sS http://web/
networking-lab exec sites.toml pc curl -6 -sS http://web/
wait
grep -a -e 'GET /' -e 'This is web' heard.txt
```

**Check:** isp has read both questions and both answers.

Last, take away the route that gw1 was given by hand, to the other end of the tunnel:

```sh
networking-lab exec sites.toml gw1 ip route get 10.93.82.1
networking-lab exec sites.toml gw1 ip route del 10.93.82.0/24
sleep 3
networking-lab exec sites.toml gw1 ip route get 10.93.82.1
networking-lab exec sites.toml pc curl -4 -sS -m2 http://web/
networking-lab down sites.toml --yes
```

**Check:** the way to the tunnel's far end went out to isp. Now it goes into the tunnel, and no page comes.

**Why:** a tunnel puts a whole packet into another one. The nodes inside see one cable, and the provider sees two
addresses that talk a lot. But **a tunnel is not a secret**: what goes in can be read on the way, unless somebody
encrypts it. And the outer packet needs a way of its own. OSPF runs inside the tunnel and also offers a route to
its far end, so without the one written by hand, the tunnel would have to go through itself.

## Build your own

No commands, only what should be true at the end.

- **A second server.** Add a host to the link `r3-srv`, which turns the cable into a switch, and start it
  with `up`. What was running keeps running. Prove that srv reaches it without a router: what does `path`
  show, and what `ip neigh`?
- **The same address twice.** Give two nodes on a link the same address with `set-link`. What does `plan`
  say, and what does `up` do?
- **Two areas.** On r3, move the interface towards srv from area 0 to area 1. Compare `show ip ospf
  database` on r1 before and after: r3 has one link fewer, and a summary takes its place. Is the way still
  the same?
- **Which cables may fail?** Unplug each in turn, and find the two that cut pc1 off from srv. Would a
  second cable, to another router, help a host that has one default gateway?
- **A way out.** Connect r1 to the internet with `connect my.toml r1 --external`, start the lab anew, and
  fetch a page from srv with `curl -4 http://1.1.1.1`. Nobody wrote a default route on r3. Where does it
  have one from? And why does the answer find its way back to an address like `10.80.3.2`? (`nft list
  ruleset` on r1.)

- **A tunnel nobody can read.** In `two-sites.toml`, join gw1 and gw2 by WireGuard instead: `wg` is in every node.
  The sites reach each other as before, and isp hears only UDP.

When you are done:

```sh
networking-lab down my.toml --yes
```

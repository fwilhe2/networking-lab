<!--
SPDX-FileCopyrightText: 2026 Florian Wilhelm

SPDX-License-Identifier: GPL-3.0-or-later
-->

# The GNOME shell

`ui_gtk/`, binary `networking-lab-gtk`. GTK 4 and libadwaita, after the GNOME Human Interface
Guidelines and the GTK shell of the [editor](https://github.com/fwilhe2/editor) template.

## The idea

**You pull cables, and a network comes alive.** The window is the drawing. Everything else stays out of
the way until it has something to say, and then says it next to the thing it is about.

Five promises, each of which can be checked:

1. **A first network in under a minute, without reading anything.** Host, router, pull a cable between
   them, Start. No dialog on that path, and no question that has a good default.
2. **It teaches while you play.** Addresses appear the moment a cable lands. The engine's commands scroll
   by as they run, exactly as you would type them. IPv4 and IPv6 are always side by side.
3. **Nothing you do is scary.** Every edit is one undo step, and removing something offers Undo rather
   than asking first. Only what cannot be undone asks: discarding a file, and removing a lab.
4. **The picture never lies.** What a node is doing is the engine's own word under its name. A
   difference between drawing and lab is shown, not smoothed over. A packet that
   moves was captured in the lab. It is only shown slower.
5. **It feels physical.** Things move under the pointer at once, snap into line, and land softly. All
   motion goes away when the system asks for reduced motion.

## The window

```
┌──────────────────────────────────────────────────────────────────────┐
│ Open  ↶ ↷              demo                   [▶ Start]  ☰  ▯        │ header bar
│                 Not running · podman                                 │
├───────────────────────────────────────────────────┬──────────────────┤
│      ┌──────────────────────────────────────┐     │ r1               │
│      │ Host Router Server │ Packets │ − ⤢ + │     │ Not running      │ floating tools
│      └──────────────────────────────────────┘     │ ( Terminal )  ⋮  │
│                                                   │                  │
│    ┌──┐       10.0.1.0/24        ┌──┐             │ Name        r1   │
│    │▭ │.2 ─────────────────── .1 │✛ │ ───         │ Kind    Router   │ inspector
│    └──┘::2  2001:db8:1::/64  ::1 └──┘             │                  │
│    pc1                            r1              │ Interfaces       │
│                                                   │ Routes           │
├───────────────────────────────────────────────────┴──────────────────┤
│ $ podman start demo-r1                                            ⌃  │ commands
└──────────────────────────────────────────────────────────────────────┘
```

- **One primary action.** Start is the only coloured button. It turns into Stop when the lab runs, and
  its tooltip gives the reason when it cannot be used.
- **The canvas has no edges.** Drag or scroll the background to move around, pinch or Ctrl-scroll to
  zoom at the pointer. Opening a file fits it to the window.
- **The inspector follows the selection:** a node, a link, or with nothing selected the whole lab, with
  its problems and a list of every node and link. The list is also how the drawing is reached without
  a pointer and with a screen reader. On a narrow window it slides over the canvas.
- **The commands** are one line at the bottom with what the engine is doing now. Click it for all of
  them.
- **The drawer** opens above that line, below the drawing, so the network stays in sight while you type.
  It has a tab for the commands, one for each terminal and one for each log that is followed. Drag its
  edge to size it.

## The gestures

| To | Do |
|---|---|
| add a node | click Host, Router, Server or Switch, or press H, R, S or L; it lands in free space |
| connect | drag from the dot that appears on a node's edge to another node |
| connect to something new | let go over empty space, and pick what it should be |
| let more nodes onto a cable | drop a node's cable on it |
| put a cable in a VLAN | select it: the VLAN is below its subnets, and more than one makes a trunk |
| arrange | drag; nodes snap into line with others and guides show it. Alt places freely |
| rename, change, address | in the inspector, which applies on Enter |
| place a file in a node | the plus beside Files. A generated one becomes yours when you change it |
| look inside | double-click a running node for a terminal, or use its menu |
| see which way packets go | Show Path… in a node's menu, or press P, then click another node |
| watch packets | Packets above the drawing, or press W. Send a ping or fetch a page from the bar, or type any command in a terminal |
| compare HTTP/1.1, 2 and 3 | "Compare HTTP/1.1, 2, 3" in the bar for packets. The panel has the three connections one below the other |
| go through them | Space plays and pauses, comma and full stop go one hop back and on, and a packet in the list is shown again |
| break the network | Unplug in the menu of a cable or in its inspector, and Plug In to mend it |
| leave a terminal | `exit`, or Ctrl+Shift+L for the keyboard alone |

A cable being pulled lights up everything it may land on, and nothing else.

**A terminal keeps its keys.** While one has the keyboard, the window only listens to Control and Shift
together: Ctrl+R searches bash's history and does not start the lab. Ctrl+Shift+C and V copy and paste.

There is one terminal and one log per node, and asking again goes back to it. A terminal that is left
closes. One that never worked stays and says why, and so does a log whose node stopped.

## How it looks

- **Nodes are tiles with a drawing on them,** a screen for a host, a fork in the way for a router,
  a box with ports for a switch and a rack for a server. All are drawn for this program. They are told apart by shape first and colour second. A tile is pale until its node runs, then it is filled. Starting
  a lab lights it up, node by node, in the order the engine really does it.
- **Cables carry their subnets in the middle** and each end's host part where it plugs in: `.1` above the
  cable for IPv4, `::1` below it for IPv6. The parts that are the same are written once.
- **A VLAN has a colour,** the same on every cable. A trunk is thick and grey, and names what it carries.
- **A port that the spanning tree keeps closed** has a small sign at its end of the cable.
- **A cable with more than two ends is a small box, and the outside is a cloud.** Neither is a node, so neither has a tile.
- **A path is one line for each IP version,** marked 4 and 6, on the cables the packets take. While one is
  shown the addresses step back. Where it ends there is a cross, and the bar below says why in words.
  It is asked again every three seconds, so a change made in a terminal moves the line too.
- **A packet is drawn as what it is:** its headers side by side, `Ethernet`, `IPv4`, `TCP`, `HTTP`, in the
  order they are on the cable. It leaves its way behind it. One that nobody got stays on the cable and says so.
- **The panel shows the seven OSI layers** of the packet from the top, as books draw them, with the ones it
  does not use in grey. Open one for its fields. Where a router changed something, the old value stands
  beside the new one: the MAC addresses on every cable, the TTL at every router, and nothing above.
- **An unplugged cable is dotted** and says so.
- **Colours are libadwaita's,** in light and dark. Red is only for what is wrong.
- **Text is the system font.** Commands and files are monospace.

## Where things are decided

The shell adds no rule. What building it showed to be missing went below it:

- `core/src/layout.rs`: where nodes without a place are drawn, where a link's middle is, the next free
  name and the next free spot. A file written by hand has no `[layout]`, and every shell should draw it
  alike.
- The first edit that changes the drawing writes down every place, in the same undo step. Otherwise
  moving one node would make the others jump.

| File | Holds |
|---|---|
| `args.rs` | `[FILE] [--render-to PNG] [--size WxH] [--dark]` |
| `menu.rs` | how each `Command` is reached, and GNOME's accelerators, as data |
| `scene.rs` | the camera, what is under the pointer, snapping. No widget |
| `paint.rs` | the drawing, with Pango on cairo. No display needed |
| `path_bar.rs` | the bar of a path: from where to where, and its lines in words |
| `player.rs` | which packet is shown, and where on its way. No widget |
| `packet_bar.rs` | the bar to send something, and the controls of the player |
| `layers.rs` | the panel with the layers of a packet, the connections, and the list of packets |
| `inspector.rs` | the panel for a node, a link or the lab |
| `file_editor.rs` | the dialog for one file placed in a node |
| `drawer.rs` | the commands, terminals and logs below the drawing |
| `lab.rs` | engine calls on worker threads, events and commands back on the main one |
| `window.rs` | the window, its gestures and dialogs, the observer bridge |

## Steps

1 to 4 are built, apart from what is listed under "Gaps".

1. **Draw.** Open, save, every gesture above, inspector, undo, problems.
2. **Run.** Start, stop, live state, commands as they run, differences from the drawing and applying
   them, terminal, logs, files, inspect.
3. **See.** After Check, select a node and every other says whether it answers, over IPv4 and IPv6.
4. **Look inside.** Terminals in the window (VTE), and logs that follow.
5. **Settle in.** A Flatpak, and releases. CI builds packages for Debian, Ubuntu and Fedora from every push.
6. **Show the state of the network.** Paths, unplugging and packets are built. The other suggestions below are not.

## Showing the state of the network

The window says which containers run, and after Check who answers whom. It says *why* something does not
answer only for one path at a time, and not what changed. These are suggestions, sketched here:

![Four sketches: routing, path, traffic and a timeline](network-state.svg)

The drawing shows **one view at a time**, chosen at the top. All at once would hide the network behind its
own numbers. Addresses and Path are what there is today.

| View | Answers | Asked of the nodes |
|---|---|---|
| 1. Routing | Do the routers know each other? Is a cable up? | `ip -j link`, `show ip ospf neighbor json`, `show ipv6 ospf neighbor json` |
| 2. Path | Which way do packets go, and where do they stop? | `traceroute` for the way, `ip -j route get` for the reason |
| 3. Traffic | Where is something going on? | `ip -j -s link`, twice, and the difference. Single packets are built, with `tcpdump` in every node |
| 4. What happened | What changed, in which order? | the differences between two answers of the above |

Beside them, the inspector would list the routes a node really has, and where each comes from: written,
found, or learned by OSPF (`show ip route json`). Today it lists only the planned ones.

All of these answered in a real lab with OSPF on podman, in 0.1 to 0.2 seconds each.

**Rules for all of them**

- Promise 4 holds: only what was measured is drawn, and what is older than a few seconds fades.
- IPv4 and IPv6 are told apart everywhere, because the interesting cases are those where they differ.
- Colour is never the only sign. A broken cable is also dashed, and every problem has words.
- Nodes are only asked while a view that needs it is open.
- The asking belongs in `engine`, so that `networking-lab path LAB pc1 srv` can print the same.

**Order.** Path is built, and so is what makes any of it worth looking at: unplugging a cable of a running
lab, and watching the network find another way. Next is Routing, then What happened, which needs the
answers of Routing. Traffic last. With a third view, the switch at the top is worth its space.

## Gaps

- A lab can only be renamed while it is stopped, because its containers carry the name.
- The images for a whole kind of node (`[images]`) are only changed in the file.
- One thing is selected at a time.
- Unplug pulls every end of a link. Only one end, as with `networking-lab unplug FILE LINK NODE`, is for
  the command line.
- A cable pulled in a terminal shows with the next change, or while a path is shown when that moves.
- Packets are looked at up to 5000 frames, and then no more until the bar is opened again. Only the first
  600 bytes of each are read, and only the protocols of these labs.
- The drawing uses libadwaita's blue, not the accent colour of the system.
- The window is at least 560 pixels wide.
- Never tried: building and pulling images from the window, packets in the window on docker, and
  `scripts/install.sh` ([issue](../../issues/checks-by-hand.md)).
- Images are pulled and built without progress in the window. It shows which command runs.

## Verification

`cargo test -p networking-lab-gtk` needs no display: every command can be reached, no accelerator is
bound twice, the pointer hits what is drawn, and two renders are the same byte for byte. How it looks is
checked by looking: `--render-to` for the canvas, and the window itself under Xvfb. The maintainer has also
used it on a real GNOME desktop, where it works well.

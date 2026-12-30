#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# examples/sample.sh [DIR]: draw a lab with every command, and run it if ENGINE is set.
#
#   ENGINE=podman examples/sample.sh
#
# It shows that everything a window can do can be scripted, and it is a test: a command that is
# not used here fails `cli/tests/cli.rs`.
set -euo pipefail

dir="${1:-$(mktemp -d)}"
bin="${NETWORKING_LAB:-networking-lab}"
file="$dir/sample.toml"
rm -f "$file" "$dir/session"
lab() { echo "+ networking-lab $*" >&2; "$bin" --session "$dir/session" "$@"; }

lab commands > /dev/null
lab new "$file" --name draft
lab rename "$file" --lab sample

# An office behind a router, and a server behind another.
lab add "$file" laptop
lab add "$file" printer
lab add "$file" r1 --kind router
lab add "$file" r2 --kind router
lab add "$file" web --kind server
lab connect "$file" laptop r1 --name office
lab connect "$file" r1 r2 --subnet 10.50.0.0/30 --subnet 2001:db8:500::/64
lab connect "$file" r2 web --name dc
lab attach "$file" office printer

# The printer is old and speaks only IPv4. The routers find their routes with OSPF.
lab set "$file" printer --ip ipv4
lab set "$file" r1 --routing ospf
lab set "$file" r2 --routing ospf
lab set-link "$file" office --subnet 10.50.1.0/24 --subnet 2001:db8:501::/64
lab set-link "$file" dc --subnet 10.50.2.0/24 --subnet 2001:db8:502::/64 --address web=10.50.2.80,2001:db8:502::80
lab move "$file" r1 200 100

# Second thoughts.
lab add "$file" mistake
lab connect "$file" mistake web --name oops
lab disconnect "$file" oops
lab detach "$file" office printer
lab undo "$file"
lab redo "$file"
lab undo "$file"
lab remove "$file" mistake
lab rename "$file" laptop pc

lab plan "$file"
lab files "$file" r1 /etc/frr/frr.conf > /dev/null
lab render "$file" --engine "${ENGINE:-podman}" > "$dir/up.sh"

[ -n "${ENGINE:-}" ] || exit 0
export NETWORKING_LAB_ENGINE="$ENGINE"
trap 'lab down "$file" --yes' EXIT

lab build networking-lab-router:trixie
lab build networking-lab-server:trixie
lab up "$file"
lab check "$file" --wait 40
lab status "$file"
lab exec "$file" pc ping -c1 web
lab exec "$file" pc curl -sS --retry 3 --retry-connrefused http://web/
lab exec "$file" r1 vtysh -c "show ipv6 ospf6 neighbor"
lab path "$file" pc web
lab packets "$file" --layers pc curl -4sS http://web/

# Pull the cable between the routers. Nothing gets across until it is back in.
lab unplug "$file" r1-r2
! lab path "$file" pc web || exit 1
lab plug "$file" r1-r2
lab check "$file" --wait 40 > /dev/null

lab inspect "$file" r1 > /dev/null
lab logs "$file" r1 > /dev/null

# Someone stops a node by hand. The lab says so, and `up` starts it again.
# This is networking-lab watch without the function above: up to bash 5.2, stopping a function that
# runs in the background leaves its program running.
"$bin" watch "$file" > "$dir/events" &
watcher=$!
trap 'kill "$watcher" 2> /dev/null || true; lab down "$file" --yes' EXIT
sleep 1
"$ENGINE" stop sample-web > /dev/null
lab status "$file" | grep -q "web: exited"
lab up "$file"
lab check "$file" --wait 20 > /dev/null
kill "$watcher"
grep -q "web:" "$dir/events"
lab log -n 5

#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build a shell and run it on a topology: the "see it working" loop.
#
#   scripts/run.sh [gtk] [FILE]
#
# With no file it draws one with examples/sample.sh, which uses every command there is, so whatever
# was just changed is on screen somewhere. It goes to $NETWORKING_LAB_DEMO (default
# /tmp/networking-lab-demo) and is drawn again on every run, so do not keep work in it. Nothing is
# started: that is what the Start button is for.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
shell="${1:-gtk}"
file="${2:-}"
demo="${NETWORKING_LAB_DEMO:-/tmp/networking-lab-demo}"

case "$shell" in
gtk) package=networking-lab-gtk ;;
*)
    echo "usage: $(basename "$0") [gtk] [FILE]" >&2
    exit 2
    ;;
esac
if ! pkg-config --exists 'gtk4 >= 4.12' 'libadwaita-1 >= 1.5' 'vte-2.91-gtk4 >= 0.76'; then
    echo "$(basename "$0"): GTK's development packages are missing; scripts/install-deps.sh installs them" >&2
    exit 1
fi

if [ -z "$file" ]; then
    cargo build --locked --manifest-path "$root/Cargo.toml" --bin networking-lab
    mkdir -p "$demo"
    # Quietly: the script tells of every command it uses. With ENGINE set it would run the lab too.
    env -u ENGINE NETWORKING_LAB="${CARGO_TARGET_DIR:-$root/target}/debug/networking-lab" \
        "$root/examples/sample.sh" "$demo" > "$demo/log" 2>&1 || {
        tail -n 5 "$demo/log" >&2
        exit 1
    }
    file="$demo/sample.toml"
fi

exec cargo run --locked --manifest-path "$root/Cargo.toml" -p "$package" -- "$file"

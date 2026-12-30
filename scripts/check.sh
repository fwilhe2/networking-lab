#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Every gate CI runs that needs no container engine. The GNOME shell is left out where GTK's
# development packages are missing, and says so.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
if pkg-config --exists 'gtk4 >= 4.12' 'libadwaita-1 >= 1.5' 'vte-2.91-gtk4 >= 0.76' 2>/dev/null; then
    cargo clippy -p networking-lab-gtk --all-targets --locked -- -D warnings
    cargo test -p networking-lab-gtk --locked
else
    echo "skipped: networking-lab-gtk, which needs GTK; scripts/install-deps.sh installs it" >&2
fi

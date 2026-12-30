#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# scripts/install-deps.sh [-y]: install what it takes to build, test and run everything here, on
# Debian, Fedora and what is made from them.
#
# Run it as yourself: it calls sudo for the packages, and Rust goes into your home. Arguments are
# passed to apt or dnf, which ask before they change anything unless given -y.
set -euo pipefail

as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }

# A Rust that is already there is left alone.
PATH="$PATH:${CARGO_HOME:-$HOME/.cargo}/bin"
rust=()
command -v cargo > /dev/null || rust=(rustup)

# In both lists: a C compiler to link with, GTK and libadwaita for the window, VTE for the terminals
# inside it, validators for the files in ui_gtk/data, and an engine to run labs on.
. /etc/os-release
case " $ID ${ID_LIKE:-} " in
*" debian "*)
    as_root apt-get update
    # What podman only recommends is what it needs to run without root.
    as_root apt-get install --install-recommends "$@" podman
    as_root apt-get install --no-install-recommends "$@" ca-certificates git gcc libc6-dev pkg-config \
        libgtk-4-dev libadwaita-1-dev libvte-2.91-gtk4-dev desktop-file-utils appstream "${rust[@]}"
    ;;
*" fedora "*)
    as_root dnf install "$@" git-core gcc pkgconf-pkg-config \
        gtk4-devel libadwaita-devel vte291-gtk4-devel desktop-file-utils appstream podman "${rust[@]}"
    ;;
*)
    echo "install-deps.sh knows Debian and Fedora, not ${PRETTY_NAME:-$ID}" >&2
    exit 1
    ;;
esac

# Debian's package is rustup itself, Fedora's is its installer.
if [ ${#rust[@]} -gt 0 ]; then
    if command -v rustup > /dev/null; then rustup default stable; else rustup-init -y; fi
fi

pkg-config --exists --print-errors 'gtk4 >= 4.12' 'libadwaita-1 >= 1.5' 'vte-2.91-gtk4 >= 0.76'
echo
cargo --version
podman --version
echo "Everything is installed. scripts/check.sh runs the checks; if it does not find cargo, open a new terminal."

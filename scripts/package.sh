#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build both programs once, and make a .deb and an .rpm of each: target/packages/.
#
# They need the glibc of the system they are built on or a newer one, so CI does this on the oldest
# one supported (.github/workflows/packages.yml).
set -euo pipefail
cd "$(dirname "$0")/.."

for tool in cargo-deb cargo-generate-rpm dpkg-shlibdeps; do
    command -v "$tool" > /dev/null || {
        echo "$(basename "$0"): $tool is missing (cargo install cargo-deb cargo-generate-rpm; dpkg-dev)" >&2
        exit 1
    }
done
out="${CARGO_TARGET_DIR:-target}/packages"
rm -rf "$out"
mkdir -p "$out"
cargo build --release --locked -p networking-lab-cli -p networking-lab-gtk
for package in networking-lab-cli networking-lab-gtk; do
    cargo deb --no-build --locked -p "$package" -o "$out/"
done
# It wants the directory of the package, not its name.
for directory in cli ui_gtk; do
    cargo generate-rpm -p "$directory" -o "$out/"
done
ls -l "$out"

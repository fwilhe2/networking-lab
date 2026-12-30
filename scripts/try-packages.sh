#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# scripts/try-packages.sh DIR: install the packages in DIR on clean systems, and run both programs.
#
# It finds what building them cannot: a dependency that is missing or named differently, a library
# that is too old, a file that did not come along. ENGINE is docker or podman (default podman).
set -euo pipefail
cd "$(dirname "$0")/.."
packages="$(cd "${1:-target/packages}" && pwd)"

inside='
set -eu
if command -v apt-get > /dev/null; then
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends /packages/*.deb
else
    dnf install -y -q --no-gpgchecks --setopt=install_weak_deps=False /packages/*.rpm
fi > /tmp/install 2>&1 || { tail -n 20 /tmp/install; exit 1; }
networking-lab plan /demo.toml > /dev/null
networking-lab-gtk /demo.toml --render-to /tmp/demo.png
test -s /tmp/demo.png
test -s /usr/share/applications/io.github.fwilhe2.NetworkingLab.desktop
test -s /usr/share/icons/hicolor/scalable/apps/io.github.fwilhe2.NetworkingLab.svg
test -s /usr/share/icons/hicolor/symbolic/apps/io.github.fwilhe2.NetworkingLab-symbolic.svg
test -s /usr/share/metainfo/io.github.fwilhe2.NetworkingLab.metainfo.xml
'
log=$(mktemp -d)
trap 'rm -rf "$log"' EXIT
declare -A running
for image in docker.io/library/debian:13 docker.io/library/ubuntu:24.04 registry.fedoraproject.org/fedora:45; do
    "${ENGINE:-podman}" run --rm --security-opt label=disable -v "$packages:/packages:ro" \
        -v "$PWD/examples/demo.toml:/demo.toml:ro" "$image" sh -c "$inside" > "$log/${image##*/}" 2>&1 &
    running[$image]=$!
done
failed=0
for image in "${!running[@]}"; do
    if wait "${running[$image]}"; then
        echo "ok      ${image##*/}"
    else
        echo "FAILED  ${image##*/}"
        cat "$log/${image##*/}"
        failed=1
    fi
done
exit $failed

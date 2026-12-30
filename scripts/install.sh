#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Florian Wilhelm
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Install the packages CI last built from main, over whatever is installed now.
#
#   scripts/install.sh [networking-lab] [networking-lab-gtk]     both if none is named
#
# Every build has the same version number, so the same version over itself is the normal case here,
# and the install is forced. Needs the GitHub CLI, logged in: the packages are only reachable that way.
set -euo pipefail

repo=fwilhe2/networking-lab
if command -v dpkg > /dev/null && command -v apt-get > /dev/null; then format=deb; else format=rpm; fi
[ $# -gt 0 ] || set -- networking-lab networking-lab-gtk

run=$(gh run list -R "$repo" --workflow packages.yml --branch main --status success --limit 1 \
    --json databaseId --jq '.[0].databaseId // empty')
if [ -z "$run" ]; then
    echo "$(basename "$0"): no packages were built from main yet" >&2
    exit 1
fi
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
# apt reads the files as a user of its own.
chmod 755 "$dir"
echo "Downloading the packages of run $run"
gh run download -R "$repo" "$run" --name "packages-$(uname -m)" --dir "$dir"

files=()
for package in "$@"; do
    # The version follows the name, or networking-lab would also match networking-lab-gtk.
    found=("$dir/$package"[-_][0-9]*."$format")
    if [ ! -e "${found[0]}" ]; then
        echo "$(basename "$0"): there is no package $package" >&2
        exit 1
    fi
    files+=("${found[@]}")
done
chmod a+r "${files[@]}"
if [ "$format" = deb ]; then
    sudo apt-get install --reinstall --allow-downgrades "${files[@]}"
else
    # dnf brings what they need. It does not replace a version by itself, which rpm then does. They are
    # not signed; rpm still checks each file against its own checksums.
    sudo dnf install --no-gpgchecks "${files[@]}"
    sudo rpm -U --force --define '_pkgverify_level digest' "${files[@]}"
fi

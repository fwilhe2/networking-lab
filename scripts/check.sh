#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Every gate CI runs that needs no container engine.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked

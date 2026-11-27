#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
# Tests must never open windows on the developer desktop.
env -u DISPLAY -u WAYLAND_DISPLAY cargo test --workspace --locked
cargo test -p yantt-vault --locked --features fault-inject --test kill_during_save
git diff --exit-code -- ui/src/gen || { echo "ui/src/gen is stale: commit regenerated bindings"; exit 1; }
test -z "$(git ls-files --others --exclude-standard ui/src/gen)" || { echo "ui/src/gen has untracked files: commit regenerated bindings"; exit 1; }
npm --prefix ui run check
npm --prefix ui test

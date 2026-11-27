#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p yantt-vault --locked --features fault-inject --test kill_during_save
npm --prefix ui run check
npm --prefix ui test

#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cargo_bin=${CARGO:-$(command -v cargo || true)}
if [ -z "$cargo_bin" ]; then cargo_bin="$HOME/.cargo/bin/cargo"; fi
subcommand=$1
shift
exec "$cargo_bin" "$subcommand" --locked --manifest-path "$root/native/Cargo.toml" "$@"

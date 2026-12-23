#!/bin/sh
# cargo fmt does not see files that build.rs includes, so format those by name.
set -e
cargo fmt -- "$@"
rustfmt --edition 2024 "$@" src/checks/*/*.rs src/cleaner/*/*.rs

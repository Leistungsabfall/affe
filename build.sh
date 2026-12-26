#!/usr/bin/env sh
# Builds the release binary (the command from README.md) and copies it to ./affe in the
# repository root (ignored by git).
set -eu
cd "$(dirname -- "$0")"
cargo build --release -p affe
cp target/release/affe ./affe
echo "Built ./affe ($(./affe -v))"

#!/usr/bin/env sh
# Runs all tests of the workspace (the command from README.md). Extra arguments are passed to
# `cargo test`, e.g. `./test.sh -p igel`.
set -eu
cd "$(dirname -- "$0")"
exec cargo test --workspace --no-fail-fast "$@"

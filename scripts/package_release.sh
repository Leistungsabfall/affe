#!/usr/bin/env sh
# Builds affe for one target and packages it like a release: dist/affe-<target>.tar.gz (containing
# `affe`, `LICENSE` and `third-party-licenses.txt`) and dist/affe-<target>.tar.gz.sha256.
#
# Usage: scripts/package_release.sh <target-triple> <version> [output-dir]
#   e.g. scripts/package_release.sh aarch64-apple-darwin 2.0.0 dist
#
# The release workflow runs this once per target; running it locally is the release dry run.
# The version ends up in the binary (`affe -v`) through AFFE_VERSION. The Rust target must be
# installed (`rustup target add <target>`), and for the musl targets a musl C compiler is needed
# (`musl-tools` provides `musl-gcc`; the C code of Oniguruma is compiled with it).
set -eu

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "Usage: $0 <target-triple> <version> [output-dir]" >&2
  exit 2
fi

TARGET="$1"
VERSION="$2"
OUT_DIR="${3:-dist}"

if ! echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
  echo "Invalid version '$VERSION' (expected x.y.z)" >&2
  exit 2
fi

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"

# The `dist` profile is `release` with whole-program optimisation (see Cargo.toml).
AFFE_VERSION="$VERSION" cargo build --profile dist --locked -p affe --target "$TARGET"

BINARY="target/$TARGET/dist/affe"
STAGE=$(mktemp -d "${TMPDIR:-/tmp}/affe-package.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT

cp "$BINARY" "$STAGE/affe"
case "$TARGET" in
  *-apple-darwin) strip -x "$STAGE/affe" ;;
  *) strip "$STAGE/affe" ;;
esac
cp LICENSE "$STAGE/LICENSE"
cp third-party-licenses.txt "$STAGE/third-party-licenses.txt"
chmod 755 "$STAGE/affe"

mkdir -p "$OUT_DIR"
ARCHIVE="affe-$TARGET.tar.gz"
tar czf "$OUT_DIR/$ARCHIVE" -C "$STAGE" affe LICENSE third-party-licenses.txt
(
  cd "$OUT_DIR"
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$ARCHIVE" > "$ARCHIVE.sha256"
  else
    shasum -a 256 "$ARCHIVE" > "$ARCHIVE.sha256"
  fi
)

echo "Created $OUT_DIR/$ARCHIVE and $OUT_DIR/$ARCHIVE.sha256"

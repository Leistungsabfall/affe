#!/usr/bin/env sh
# Tests the `install` script without network access: a local directory plays the GitHub release
# (AFFE_RELEASE_BASE_URL=file://...) and every run uses a temporary HOME.
#
# Usage: sh scripts/test_install.sh
# Environment: AFFE_BIN  an existing affe binary to package (default: build target/release/affe)
#              INSTALL_SHELL  the shell that runs the installer (default: sh)
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
INSTALL="$ROOT/install"
INSTALL_SHELL="${INSTALL_SHELL:-sh}"
VERSION='9.9.9'

if [ -z "${AFFE_BIN:-}" ]; then
  (cd "$ROOT" && cargo build --release -p affe)
  AFFE_BIN="$ROOT/target/release/affe"
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/affe-test-install.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

FAILURES=0
pass() { echo "ok   - $1"; }
fail() {
  echo "FAIL - $1"
  FAILURES=$((FAILURES + 1))
}
check() { # check <description> <command...>
  desc="$1"
  shift
  if "$@" > /dev/null 2>&1; then pass "$desc"; else fail "$desc"; fi
}
check_not() { # check_not <description> <command...>
  desc="$1"
  shift
  if "$@" > /dev/null 2>&1; then fail "$desc"; else pass "$desc"; fi
}
count_lines() { grep -Fxc "$2" "$1" || true; }

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  else
    shasum -a 256 "$1" | cut -d ' ' -f 1
  fi
}

# The target the installer detects on this machine.
TARGET=$(AFFE_PRINT_TARGET=1 HOME="$WORK" "$INSTALL_SHELL" "$INSTALL")
ARCHIVE="affe-$TARGET.tar.gz"
echo "target: $TARGET"

# --- helpers --------------------------------------------------------------------------------

# make_release <dir> <binary> [dot]: a release directory with the archive and its checksum file.
# Like the real releases (scripts/package_release.sh), the archive holds `affe`, `LICENSE` and
# `third-party-licenses.txt`; with a third argument the members are stored with a `./` prefix.
make_release() {
  rel="$1"
  bin="$2"
  rm -rf "$rel"
  mkdir -p "$rel/$VERSION" "$WORK/stage"
  rm -rf "$WORK/stage"
  mkdir -p "$WORK/stage"
  cp "$bin" "$WORK/stage/affe"
  chmod 755 "$WORK/stage/affe"
  echo 'MIT License' > "$WORK/stage/LICENSE"
  echo 'Third-party licenses' > "$WORK/stage/third-party-licenses.txt"
  if [ -n "${3:-}" ]; then
    tar czf "$rel/$VERSION/$ARCHIVE" -C "$WORK/stage" .
  else
    tar czf "$rel/$VERSION/$ARCHIVE" -C "$WORK/stage" affe LICENSE third-party-licenses.txt
  fi
  echo "$(sha256_of "$rel/$VERSION/$ARCHIVE")  $ARCHIVE" > "$rel/$VERSION/$ARCHIVE.sha256"
}

# new_home <name>: a clean HOME with some shell profiles
new_home() {
  h="$WORK/$1"
  rm -rf "$h"
  mkdir -p "$h"
  : > "$h/.zshrc"
  echo '# my bashrc' > "$h/.bashrc"
  : > "$h/.profile"
  echo "$h"
}

# installed_files <dir>: the names in <dir>, sorted bytewise, each followed by a space
installed_files() {
  ls -A "$1" | LC_ALL=C sort | tr '\n' ' '
}

# run_install <home> <release-dir>: runs the installer, output in $WORK/out
run_install() {
  HOME="$1" AFFE_RELEASE_BASE_URL="file://$2" AFFE_VERSION="$VERSION" \
    "$INSTALL_SHELL" "$INSTALL" > "$WORK/out" 2>&1
}

REL="$WORK/release"
make_release "$REL" "$AFFE_BIN"

# --- 1. target detection --------------------------------------------------------------------
mkdir -p "$WORK/fakebin"
cat > "$WORK/fakebin/uname" << 'EOF'
#!/bin/sh
case "$1" in
  -s) echo "$FAKE_OS" ;;
  -m) echo "$FAKE_ARCH" ;;
esac
EOF
chmod 755 "$WORK/fakebin/uname"
# A fake sysctl reports Rosetta when FAKE_TRANSLATED=1 (and keeps a real macOS host from doing so).
printf '#!/bin/sh\necho "${FAKE_TRANSLATED:-0}"\n' > "$WORK/fakebin/sysctl"
chmod 755 "$WORK/fakebin/sysctl"

detect() { # detect <os> <arch> [<translated by Rosetta: 0 or 1>]
  PATH="$WORK/fakebin:$PATH" FAKE_OS="$1" FAKE_ARCH="$2" FAKE_TRANSLATED="${3:-0}" HOME="$WORK" \
    AFFE_PRINT_TARGET=1 "$INSTALL_SHELL" "$INSTALL" 2> /dev/null || true
}
check 'Linux x86_64'  test "$(detect Linux x86_64)" = 'x86_64-unknown-linux-musl'
check 'Linux amd64'   test "$(detect Linux amd64)" = 'x86_64-unknown-linux-musl'
check 'Linux aarch64' test "$(detect Linux aarch64)" = 'aarch64-unknown-linux-musl'
check 'Linux arm64'   test "$(detect Linux arm64)" = 'aarch64-unknown-linux-musl'
check 'Darwin x86_64' test "$(detect Darwin x86_64)" = 'x86_64-apple-darwin'
check 'Darwin arm64'  test "$(detect Darwin arm64)" = 'aarch64-apple-darwin'
check 'Darwin x86_64 under Rosetta' test "$(detect Darwin x86_64 1)" = 'aarch64-apple-darwin'
check_not 'unsupported architecture is refused' \
  env PATH="$WORK/fakebin:$PATH" FAKE_OS=Linux FAKE_ARCH=riscv64 HOME="$WORK" "$INSTALL_SHELL" "$INSTALL"
check_not 'unsupported OS is refused' \
  env PATH="$WORK/fakebin:$PATH" FAKE_OS=FreeBSD FAKE_ARCH=x86_64 HOME="$WORK" "$INSTALL_SHELL" "$INSTALL"

# --- 2. fresh install -----------------------------------------------------------------------
H=$(new_home home1)
check 'fresh install succeeds' run_install "$H" "$REL"
check 'binary is installed' test -x "$H/.affe/affe"
check 'installed binary runs' "$H/.affe/affe" -v
check 'LICENSE is installed' grep -Fqx 'MIT License' "$H/.affe/LICENSE"
check 'third-party-licenses.txt is installed' \
  grep -Fqx 'Third-party licenses' "$H/.affe/third-party-licenses.txt"
check 'the binary and the license files are installed' \
  test "$(installed_files "$H/.affe")" = 'LICENSE affe third-party-licenses.txt '
check 'no backup is left' test ! -e "$H/.affe.bak"
check 'PATH line added to .zshrc' test "$(count_lines "$H/.zshrc" 'export PATH="$PATH:$HOME/.affe"')" = 1
check 'PATH line added to .bashrc' test "$(count_lines "$H/.bashrc" 'export PATH="$PATH:$HOME/.affe"')" = 1
check 'existing .bashrc content is kept' grep -Fqx '# my bashrc' "$H/.bashrc"
check 'PATH line added to .profile' test "$(count_lines "$H/.profile" 'export PATH="$PATH:$HOME/.affe"')" = 1
check 'missing profiles are not created' test ! -e "$H/.zprofile" -a ! -e "$H/.bash_profile"
check 'completion text mentions core.editor' grep -Fq 'git config --global core.editor affe' "$WORK/out"
check 'no temporary files are left behind' test -z "$(ls "$WORK" | grep '^affe-install\.' || true)"

# --- 3. re-install: idempotent, backup removed ------------------------------------------------
echo marker > "$H/.affe/marker"
check 're-install succeeds' run_install "$H" "$REL"
check 'PATH line is still there once' test "$(count_lines "$H/.zshrc" 'export PATH="$PATH:$HOME/.affe"')" = 1
check 'old installation was replaced' test ! -e "$H/.affe/marker"
check 'no backup is left after a re-install' test ! -e "$H/.affe.bak"
check 'the license files are installed by a re-install' \
  test -f "$H/.affe/LICENSE" -a -f "$H/.affe/third-party-licenses.txt"

# --- 3b. archive members stored as ./affe, ./LICENSE, ... ---------------------------------------
DOT="$WORK/release-dot"
make_release "$DOT" "$AFFE_BIN" dot
H5=$(new_home home5)
check 'install from an archive with ./ members succeeds' run_install "$H5" "$DOT"
check 'the binary from ./affe is installed' test -x "$H5/.affe/affe"
check 'the license files from the ./ archive are installed' \
  test "$(installed_files "$H5/.affe")" = 'LICENSE affe third-party-licenses.txt '

# --- 3c. an archive without license files: only the binary ---------------------------------------
BARE="$WORK/release-bare"
mkdir -p "$BARE/$VERSION"
rm -rf "$WORK/stage3" && mkdir -p "$WORK/stage3"
cp "$AFFE_BIN" "$WORK/stage3/affe" && chmod 755 "$WORK/stage3/affe"
echo 'not installed' > "$WORK/stage3/README"
tar czf "$BARE/$VERSION/$ARCHIVE" -C "$WORK/stage3" affe README
echo "$(sha256_of "$BARE/$VERSION/$ARCHIVE")  $ARCHIVE" > "$BARE/$VERSION/$ARCHIVE.sha256"
H6=$(new_home home6)
check 'install from an archive without license files succeeds' run_install "$H6" "$BARE"
check 'only the binary is installed from it (no other files)' test "$(installed_files "$H6/.affe")" = 'affe '

# --- 4. failing download: old installation stays -----------------------------------------------
echo marker > "$H/.affe/marker"
check_not 'missing release fails' run_install "$H" "$WORK/nonexistent-release"
check 'old installation is intact after a failed download' test -f "$H/.affe/marker" -a -x "$H/.affe/affe"
check 'failure message names the URL' grep -Fq "Downloading file://$WORK/nonexistent-release/$VERSION/$ARCHIVE failed" "$WORK/out"

# --- 5. checksum mismatch ---------------------------------------------------------------------
BAD="$WORK/release-badsum"
cp -R "$REL" "$BAD"
echo "0000000000000000000000000000000000000000000000000000000000000000  $ARCHIVE" > "$BAD/$VERSION/$ARCHIVE.sha256"
check_not 'checksum mismatch fails' run_install "$H" "$BAD"
check 'mismatch is reported' grep -Fq 'Checksum mismatch' "$WORK/out"
check 'old installation is intact after a checksum mismatch' test -f "$H/.affe/marker"

# --- 6. no checksum file: warning only --------------------------------------------------------
NOSUM="$WORK/release-nosum"
cp -R "$REL" "$NOSUM"
rm "$NOSUM/$VERSION/$ARCHIVE.sha256"
H2=$(new_home home2)
check 'install without checksum file succeeds' run_install "$H2" "$NOSUM"
check 'missing checksum file gives a warning' grep -Fq 'no checksum file found' "$WORK/out"

# --- 7. broken archives -----------------------------------------------------------------------
EMPTY="$WORK/release-empty"
mkdir -p "$EMPTY/$VERSION"
: > "$EMPTY/$VERSION/$ARCHIVE"
check_not 'empty download fails' run_install "$H" "$EMPTY"
check 'empty download is reported' grep -Fq 'is empty' "$WORK/out"

NOTAR="$WORK/release-notar"
mkdir -p "$NOTAR/$VERSION"
echo 'this is not a tarball' > "$NOTAR/$VERSION/$ARCHIVE"
check_not 'invalid archive fails' run_install "$H" "$NOTAR"
check 'invalid archive is reported' grep -Fq 'not a valid tar.gz' "$WORK/out"

NOBIN="$WORK/release-nobin"
mkdir -p "$NOBIN/$VERSION" "$WORK/stage2"
echo hi > "$WORK/stage2/README"
tar czf "$NOBIN/$VERSION/$ARCHIVE" -C "$WORK/stage2" README
check_not 'archive without the binary fails' run_install "$H" "$NOBIN"
check 'old installation is intact after broken archives' test -f "$H/.affe/marker"

# --- 8. rollback after the old installation was moved away -------------------------------------
printf '#!/bin/sh\nexit 1\n' > "$WORK/broken-affe"
BROKEN="$WORK/release-broken"
make_release "$BROKEN" "$WORK/broken-affe"
check_not 'a binary that does not run fails' run_install "$H" "$BROKEN"
check 'rollback is announced' grep -Fq 'Rolling back all changes' "$WORK/out"
check 'old installation is restored by the rollback' test -f "$H/.affe/marker" -a -x "$H/.affe/affe"
check 'the restored installation still runs' "$H/.affe/affe" -v
check 'no backup is left after the rollback' test ! -e "$H/.affe.bak"

# a failed first installation leaves nothing behind
H3=$(new_home home3)
check_not 'failed first installation fails' run_install "$H3" "$BROKEN"
check 'failed first installation leaves no directory' test ! -e "$H3/.affe" -a ! -e "$H3/.affe.bak"
check 'failed first installation leaves profiles untouched' test ! -s "$H3/.zshrc"

# --- 9. custom install dir --------------------------------------------------------------------
H4=$(new_home home4)
check 'AFFE_INSTALL_DIR install succeeds' env AFFE_INSTALL_DIR="$H4/custom" HOME="$H4" \
  AFFE_RELEASE_BASE_URL="file://$REL" AFFE_VERSION="$VERSION" "$INSTALL_SHELL" "$INSTALL" > "$WORK/out" 2>&1
check 'custom install dir has the binary' test -x "$H4/custom/affe"
check 'PATH line uses the custom dir' grep -Fqx "export PATH=\"\$PATH:$H4/custom\"" "$H4/.zshrc"

# --- 10. invalid version ----------------------------------------------------------------------
check_not 'invalid AFFE_VERSION is refused' env AFFE_VERSION='1.2' HOME="$H4" \
  AFFE_RELEASE_BASE_URL="file://$REL" "$INSTALL_SHELL" "$INSTALL"

echo
if [ "$FAILURES" -ne 0 ]; then
  echo "$FAILURES check(s) failed"
  exit 1
fi
echo 'All install checks passed'

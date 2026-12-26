#!/usr/bin/env bash
# Recreates the media of the carousel in index.html, each showing affe in an iTerm2 window:
#
#   res/video_000.webm        mouse support: selecting, clicking, scrolling
#   res/screenshot_000.png    git integration (inline git diff, git minimap)
#   res/screenshot_001.png    autocompletion
#   res/screenshot_002.png    inline git blame
#   res/screenshot_003.png    find & replace
#   res/screenshot_004.png    keyboard shortcuts (the Edit menu)
#   res/screenshot_005.png    the paint easter egg
#
# Usage: ./update_gallery.sh [--screenshots-only]
#
# Needs macOS with iTerm2, python3, git, a Rust toolchain and, from Homebrew, ffmpeg, cliclick and
# ImageMagick (`brew install ffmpeg cliclick imagemagick`). The app that runs this script needs the
# Screen Recording permission (screenshots, video) and, for the video, the Accessibility permission
# (cliclick moves the mouse); both are in System Settings > Privacy & Security.
#
# The scenes use a clone of the committed state of this repository, so uncommitted changes do not
# show up. The windows use a temporary iTerm2 profile (fixed font and colours), which is removed
# afterwards. Do not use the mouse or the keyboard while the script runs (about two minutes).
set -euo pipefail

ROOT=$(cd -- "$(dirname -- "$0")" && pwd)
RES="$ROOT/res"
# Window bounds in points: left, top, right, bottom (the 16:9-ish frame of the carousel).
LEFT=100
TOP=100
WIDTH=1110
HEIGHT=626
# The size of the media on the website (index.html).
OUT_WIDTH=1850
OUT_HEIGHT=1043
# The page background behind the rounded corners of the window in the video: the body
# background (--bs-body-bg) of the Bootswatch "slate" theme in res/bootstrap.min.css.
# (index.html also clips the corners: .window-video in res/custom.css.)
PAGE_BACKGROUND='#272b30'
PROFILE_NAME='affe-gallery'
PROFILE_FILE="$HOME/Library/Application Support/iTerm2/DynamicProfiles/affe-gallery.json"

VIDEO=1
case "${1:-}" in
  '') ;;
  --screenshots-only) VIDEO=0 ;;
  *)
    echo "Usage: $0 [--screenshots-only]" >&2
    exit 2
    ;;
esac

fail() {
  echo "update_gallery: $*" >&2
  exit 1
}

# --- checks ------------------------------------------------------------------------------------

[ "$(uname -s)" = Darwin ] || fail 'this script needs macOS (it drives iTerm2)'
osascript -e 'id of application "iTerm2"' > /dev/null 2>&1 || fail 'iTerm2 is not installed'
for tool in python3 git cargo magick screencapture; do
  command -v "$tool" > /dev/null || fail "$tool is not installed"
done
if [ "$VIDEO" = 1 ]; then
  for tool in ffmpeg ffprobe cliclick; do
    command -v "$tool" > /dev/null || fail "$tool is not installed (brew install ffmpeg cliclick)"
  done
  if grep -q 'Accessibility privileges not enabled' <<< "$(cliclick p 2>&1)"; then
    fail 'cliclick may not control the mouse: give the app that runs this script the Accessibility
permission (System Settings > Privacy & Security > Accessibility), or run with --screenshots-only'
  fi
fi

# --- set up ------------------------------------------------------------------------------------

WORK=$(mktemp -d "${TMPDIR:-/tmp}/affe-gallery.XXXXXX")
WINDOWS=()
cleanup() {
  for id in "${WINDOWS[@]+"${WINDOWS[@]}"}"; do
    osascript -e "tell application \"iTerm2\" to close (window id $id)" > /dev/null 2>&1 || true
  done
  rm -f "$PROFILE_FILE"
  rm -rf "$WORK"
}
trap cleanup EXIT

echo '==> Building affe'
"$ROOT/build.sh" > /dev/null
AFFE="$ROOT/affe"
(cd "$ROOT" && cargo build --quiet --release -p affe --example gallery_paint)
GALLERY_PAINT="$ROOT/target/release/examples/gallery_paint"

echo '==> Cloning the committed state of the repository'
git clone --quiet "$ROOT" "$WORK/repo"
REPO="$WORK/repo"
MAIN_RS="crates/affe/src/main.rs"

mkdir -p "$(dirname -- "$PROFILE_FILE")"
cat > "$PROFILE_FILE" << 'EOF'
{
  "Profiles": [
    {
      "Name": "affe-gallery",
      "Guid": "affe-gallery-profile",
      "Normal Font": "Menlo-Regular 14",
      "Use Non-ASCII Font": false,
      "Horizontal Spacing": 1,
      "Vertical Spacing": 1,
      "Background Color": {"Red Component": 0.2, "Green Component": 0.2, "Blue Component": 0.2, "Alpha Component": 1, "Color Space": "sRGB"},
      "Foreground Color": {"Red Component": 0.8, "Green Component": 0.8, "Blue Component": 0.8, "Alpha Component": 1, "Color Space": "sRGB"},
      "Transparency": 0,
      "Blur": false,
      "Prompt Before Closing 2": 0,
      "Close Sessions On End": true,
      "Terminal Type": "xterm-256color",
      "Silence Bell": true,
      "Show Mark Indicators": false
    }
  ]
}
EOF
sleep 2 # iTerm2 picks up dynamic profiles asynchronously

# --- iTerm2 helpers ----------------------------------------------------------------------------

ESC=$'\033'
DOWN="${ESC}[B"
UP="${ESC}[A"
RIGHT="${ESC}[C"
END_KEY="${ESC}[F"
F3="${ESC}OR"
F7="${ESC}[18~"
CTRL_B=$'\002'
CTRL_F=$'\006'
CTRL_END="${ESC}[1;5F"
CTRL_R=$'\022'
ENTER=$'\r'

# open_window <name> <directory> <command...>: opens a window that runs the command in the directory
# once the window has its final size; sets WID.
open_window() {
  local name="$1" dir="$2"
  shift 2
  local script="$WORK/run-$name.sh"
  {
    echo '#!/bin/bash'
    printf 'cd %q || exit 1\n' "$dir"
    echo 'sleep 1.5'
    printf 'touch %q\n' "$WORK/ready-$name"
    printf '%q ' "$@"
    echo
  } > "$script"
  chmod +x "$script"
  WID=$(osascript -e "tell application \"iTerm2\" to return id of (create window with profile \"$PROFILE_NAME\" command \"$script\")")
  WINDOWS+=("$WID")
  osascript -e "tell application \"iTerm2\" to set bounds of (window id $WID) to {$LEFT, $TOP, $((LEFT + WIDTH)), $((TOP + HEIGHT))}"
  local waited=0
  until [ -e "$WORK/ready-$name" ]; do
    sleep 0.2
    waited=$((waited + 1))
    [ "$waited" -lt 100 ] || fail "the window for $name did not start"
  done
  sleep 1.5 # affe starts and draws
}

# send <text>: types the text (and escape sequences) into the window WID.
send() {
  osascript - "$WID" "$1" << 'EOF' > /dev/null
on run argv
  tell application "iTerm2" to tell current session of (window id ((item 1 of argv) as integer)) to write text (item 2 of argv) newline NO
end run
EOF
}

# ctrl_space: Ctrl+Space (a NUL byte, which cannot be passed as an argument).
ctrl_space() {
  osascript -e "tell application \"iTerm2\" to tell current session of (window id $WID) to write text (character id 0) newline NO" > /dev/null
}

# wheel <steps> <up|down>: turns the mouse wheel (real events, at the pointer; cliclick has none).
# iTerm2 reports at most one step per ~8 ms and drops the rest, so the steps are 10 ms apart.
wheel() {
  local delta=-1
  [ "$2" = down ] || delta=1
  osascript -l JavaScript - "$1" "$delta" << 'EOF' > /dev/null
ObjC.import('CoreGraphics');
function run(argv) {
  for (var i = 0; i < parseInt(argv[0]); i++) {
    $.CGEventPost($.kCGHIDEventTap, $.CGEventCreateScrollWheelEvent2(null, $.kCGScrollEventUnitLine, 1, parseInt(argv[1]), 0, 0));
    delay(0.01);
  }
}
EOF
}

# repeat <n> <text>
repeat() {
  local out='' i
  for ((i = 0; i < $1; i++)); do out+="$2"; done
  printf '%s' "$out"
}

# goto_line <line> [<row>]: puts the cursor on the line; with a row, the line is shown on that
# row of the text area (1 = the top; the line must be at least that far down the file). The
# editor scrolls only when it draws, so it gets the time to draw between going past the line and
# coming back to it.
goto_line() {
  local below=0
  if [ -n "${2:-}" ]; then
    below=$((ROWS - 3 - $2)) # the text area: all rows but the menu bar and the two status bars
  fi
  send "$(repeat $(($1 - 1 + below)) "$DOWN")"
  if [ "$below" -gt 0 ]; then
    sleep 0.3
    send "$(repeat "$below" "$UP")"
  fi
}

close_window() {
  osascript -e "tell application \"iTerm2\" to close (window id $WID)" > /dev/null 2>&1 || true
  sleep 0.5
}

# shot <name>: captures the window WID (with its frame) as res/<name>.png.
shot() {
  screencapture -x -o -l "$WID" "$WORK/$1.png"
  magick "$WORK/$1.png" -resize "${OUT_WIDTH}x${OUT_HEIGHT}!" -strip "$RES/$1.png"
  echo "    res/$1.png"
}

# --- calibration: where the cells of the terminal are on the screen ---------------------------

echo '==> Calibrating'
open_window calibrate "$WORK" sh -c 'stty size > size.txt; printf "\033[2J\033[2;2H\033[48;2;255;0;0m \033[0m\033[2;4H\033[48;2;255;0;0m \033[0m\033[4;2H\033[48;2;255;0;0m \033[0m"; sleep 60'
screencapture -x -o -l "$WID" "$WORK/calibrate.png"
close_window
read -r ROWS COLUMNS < "$WORK/size.txt"
# CELL: x0 y0 cell_width cell_height (in points, relative to the window) of cell (1, 1)'s corner.
CELL=$(python3 - "$WORK/calibrate.png" "$WIDTH" << 'EOF'
import re, subprocess, sys
image, width_pt = sys.argv[1], int(sys.argv[2])
size = subprocess.run(['magick', 'identify', '-format', '%w %h', image], capture_output=True, text=True, check=True).stdout.split()
scale = int(size[0]) / width_pt
# The red cells are in the top-left corner of the text area.
crop = f'{int(400 * scale)}x{int(250 * scale)}+0+0'
text = subprocess.run(['magick', image, '-crop', crop, '+repage', '-depth', '8', 'txt:-'], capture_output=True, text=True, check=True).stdout
red = []
for m in re.finditer(r'^(\d+),(\d+): \((\d+),(\d+),(\d+)', text, re.M):
    x, y, r, g, b = map(int, m.groups())
    if r >= 250 and g <= 8 and b <= 8:  # exactly the red of the cells, not the close button
        red.append((x, y))
def runs(values):
    values = sorted(set(values))
    out = [[values[0], values[0]]]
    for v in values[1:]:
        if v == out[-1][1] + 1:
            out[-1][1] = v
        else:
            out.append([v, v])
    return [r for r in out if r[1] - r[0] >= 4]  # a cell is wider and higher than a few pixels
rows = runs([y for _, y in red])
first_row = rows[0]
cols = runs([x for x, y in red if first_row[0] <= y <= first_row[1]])
if len(rows) != 2 or len(cols) != 2:
    sys.exit(f'calibration failed: rows {rows}, columns {cols}')
cw = (cols[1][0] - cols[0][0]) / 2
ch = (rows[1][0] - rows[0][0]) / 2
print(f'{(cols[0][0] - cw) / scale:.3f} {(rows[0][0] - ch) / scale:.3f} {cw / scale:.3f} {ch / scale:.3f}')
EOF
)
read -r CELL_X0 CELL_Y0 CELL_W CELL_H <<< "$CELL"
echo "    $COLUMNS x $ROWS cells of ${CELL_W} x ${CELL_H} points"

# point <column> <row>: the screen position (points) of the middle of a cell (1-based).
point() {
  python3 -c "print(f'{round($LEFT + $CELL_X0 + ($1 - 0.5) * $CELL_W)},{round($TOP + $CELL_Y0 + ($2 - 0.5) * $CELL_H)}')"
}

# --- the video ---------------------------------------------------------------------------------

record_video() {
  echo '==> Recording res/video_000.webm'
  open_window video "$REPO" "$AFFE" "$MAIN_RS"
  osascript -e "tell application \"iTerm2\" to activate" \
    -e "tell application \"iTerm2\" to select (window id $WID)"
  screencapture -x -o -l "$WID" "$WORK/video-frame.png"
  local seconds=15
  # Text rows: the file's line n is on row n + 2 (below the menu bar and the top status bar).
  cliclick m:"$(point $((COLUMNS / 2)) $((ROWS / 2)))"
  screencapture -x -v -V "$seconds" -R "$LEFT,$TOP,$WIDTH,$HEIGHT" "$WORK/video.mov" &
  local recorder=$!
  sleep 1
  # Select a few lines by dragging (the text starts in column 8).
  cliclick -e 300 m:"$(point 8 9)"
  cliclick dd:"$(point 8 9)"
  cliclick -e 600 dm:"$(point 40 13)"
  cliclick du:"$(point 40 13)"
  sleep 0.8
  # A click drops the selection and moves the cursor.
  cliclick -e 300 m:"$(point 24 17)" c:"$(point 24 17)"
  sleep 0.8
  # A double click selects a word (`AffeApp` in `use affe::app::{AffeApp, ...}`).
  cliclick -e 300 m:"$(point 26 11)" w:300 dc:"$(point 26 11)"
  sleep 1
  # A longer selection.
  cliclick -e 300 m:"$(point 8 15)"
  cliclick dd:"$(point 8 15)"
  cliclick -e 700 dm:"$(point 60 21)"
  cliclick du:"$(point 60 21)"
  sleep 1
  cliclick -e 300 m:"$(point 30 23)" c:"$(point 30 23)"
  sleep 0.6
  # Scroll down and back up to the top with the wheel.
  wheel 120 down
  sleep 0.8
  wheel 160 up
  sleep 0.6
  cliclick -e 300 m:"$(point 14 6)" c:"$(point 14 6)"
  wait "$recorder"
  close_window

  # The corners of the window show the desktop: replace them with the page background, using
  # the transparency of the screenshot of the same window.
  magick "$WORK/video-frame.png" -alpha extract "$WORK/video-mask.png"
  local size
  size=$(ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of csv=s=x:p=0 "$WORK/video.mov")
  # Two-pass VP9 at constant quality: CRF 46 and 24 fps keep the text clean at about 800 KB.
  local encode=(
    ffmpeg -v error -y -ss 0.5 -i "$WORK/video.mov" -loop 1 -i "$WORK/video-mask.png"
    -filter_complex "[1:v]scale=$size,format=gray[mask];[0:v]format=rgba[video];[video][mask]alphamerge[window];color=c=$PAGE_BACKGROUND:s=${size}[page];[page][window]overlay=shortest=1,scale=$OUT_WIDTH:$OUT_HEIGHT:flags=lanczos,fps=24,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"
    -t $((seconds - 1)) -an -c:v libvpx-vp9 -b:v 0 -crf 46 -row-mt 1 -deadline good -cpu-used 1
    -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv
    -passlogfile "$WORK/vp9"
  )
  "${encode[@]}" -pass 1 -f null /dev/null
  "${encode[@]}" -pass 2 "$RES/video_000.webm"
  echo '    res/video_000.webm'
}

if [ "$VIDEO" = 1 ]; then
  record_video
fi

# --- the screenshots ---------------------------------------------------------------------------

echo '==> Taking the screenshots'

# Uncommitted changes in main.rs for the git diff marks and the minimap: changed, added and
# deleted lines near the top, more changes further down. Prints the line of the added TODO
# comment, the line after which the completion scene types and the line the find scene starts on.
read -r TODO_LINE COMPLETION_LINE FIND_LINE < <(python3 - "$REPO/$MAIN_RS" << 'EOF'
import sys
path = sys.argv[1]
lines = open(path, encoding='utf-8').read().split('\n')
def find(text):
    for i, line in enumerate(lines):
        if text in line:
            return i
    sys.exit(f'update_gallery: main.rs has no line containing {text!r}')
lines[find("eprintln!(\"Try 'affe --help'")] = lines[find("eprintln!(\"Try 'affe --help'")].replace(
    "Try 'affe --help' for more information.", "Run 'affe --help' to see all options.")
lines[find('use igel::{')] = lines[find('use igel::{')].replace('Terminal}', 'Terminal, Ui}')
del lines[find('use affe::first_frame::ExitAfterFirstFrame;')]
at = find('use affe::{cli, ') + 1
lines[at:at] = ['use affe::theme;']
at = find('fn main() -> ExitCode {')
lines[at:at] = ['// TODO: open "affe <file>:<line>" at that line']
todo = at + 1
# Further down (the minimap): a modified line and a few added lines.
for fraction, added in ((0.55, ['    // Keep the terminal usable if the editor panics.']), (0.8, None)):
    i = int(len(lines) * fraction)
    while not lines[i].rstrip().endswith(';'):
        i += 1
    if added:
        lines[i + 1:i + 1] = added
    else:
        lines[i] += ' // checked'
open(path, 'w', encoding='utf-8').write('\n'.join(lines))
print(todo, find('let read_only = match check_file(') + 1, find('let Some(path) = cli.path') + 1)
EOF
)

# Git integration: the diff marks next to the line numbers and the minimap next to the scrollbar.
open_window git "$REPO" "$AFFE" "$MAIN_RS"
sleep 1.5 # the git diff is computed in the background
goto_line "$TODO_LINE"
send "$END_KEY"
sleep 0.5
shot screenshot_000
close_window

# Autocompletion: a new line, a prefix and Ctrl+Space (in the upper half, above the caption).
open_window completion "$REPO" "$AFFE" "$MAIN_RS"
goto_line "$COMPLETION_LINE" 8
send "$END_KEY$ENTER"
send 'let checked = check' # Enter keeps the indentation
ctrl_space
sleep 0.8
shot screenshot_001
close_window

# Inline git blame (Ctrl+B) of the file with the most commits, at its end (the older releases).
open_window blame "$REPO" "$AFFE" CHANGELOG.md
send "$CTRL_B"
sleep 2 # git blame runs in the background
send "$CTRL_END"
sleep 0.5
shot screenshot_002
close_window

# Find & replace: a search (Ctrl+F) from a line in the upper half, its replacement (Ctrl+R)
# and the third match from there.
open_window find "$REPO" "$AFFE" "$MAIN_RS"
goto_line "$FIND_LINE" 6
send "$CTRL_F"
sleep 0.3
send 'path'
send "$CTRL_R"
sleep 0.3
send 'file_path'
send "$F3$F3"
sleep 0.5
shot screenshot_003
close_window

# Keyboard shortcuts: the Edit menu (F7, then Right).
open_window menu "$REPO" "$AFFE" "$MAIN_RS"
goto_line 8
send "$F7"
sleep 0.3
send "$RIGHT"
sleep 0.5
shot screenshot_004
close_window

# The paint easter egg with a diagram drawn for the size of the terminal.
open_window paint "$WORK" sh -c "\"$GALLERY_PAINT\" mydiagram.paint \$(tput cols) \$(tput lines) && exec \"$AFFE\" mydiagram.paint"
shot screenshot_005
close_window

echo 'Done. Check the media with: open index.html'

#!/bin/sh
# Measures the CPU use of an idle Affe (Requirement 8.3: approximately 0% CPU while no input,
# timer or background event is pending).
#
# Starts the release binary on a generated 100 000-line file inside a pseudo-terminal (the
# `script` utility, no other dependency), waits for the startup work to settle (the highlighter
# catches up on the whole file, about 2 s of CPU), then samples the CPU time of the process over
# an idle window. Prints the CPU use in percent of one core and the thread count, and exits with
# status 1 if the CPU use is above the threshold. Works on Linux (/proc) and macOS (ps).
#
# Usage: scripts/idle_cpu.sh [binary]
#   binary                 default: target/release/affe (build it with `cargo build --release`)
# Environment:
#   IDLE_LINES=100000      lines of the generated file
#   IDLE_SETTLE=5          seconds to wait before the window starts
#   IDLE_WINDOW=10         seconds of the idle window
#   IDLE_THRESHOLD=1.0     maximum CPU use in percent of one core
set -eu
LC_NUMERIC=C
export LC_NUMERIC

root=$(cd "$(dirname "$0")/.." && pwd)
bin=${1:-$root/target/release/affe}
lines=${IDLE_LINES:-100000}
settle=${IDLE_SETTLE:-5}
window=${IDLE_WINDOW:-10}
threshold=${IDLE_THRESHOLD:-1.0}

if [ ! -x "$bin" ]; then
    echo "idle_cpu: $bin not found; run 'cargo build --release -p affe' first" >&2
    exit 2
fi
if ! command -v script >/dev/null 2>&1; then
    echo "idle_cpu: the 'script' utility is needed to allocate a pseudo-terminal" >&2
    exit 2
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/affe-idle.XXXXXX")
pid=
cleanup() {
    if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; fi
    if [ -s "$work/feeder" ]; then kill "$(cat "$work/feeder")" 2>/dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

awk -v n="$lines" 'BEGIN {
    for (i = 0; i < n; i++)
        printf "def func_%d(self, value):  # return the Value of item_%d here\n", i, i
}' >"$work/big.py"

# The wall clock in seconds with fractions: GNU date, else perl, else whole seconds.
now() {
    if t=$(date +%s.%N 2>/dev/null) && [ "${t#*N}" = "$t" ]; then
        echo "$t"
    elif command -v perl >/dev/null 2>&1; then
        perl -MTime::HiRes=time -e 'printf "%.3f\n", time'
    else
        date +%s
    fi
}

os=$(uname -s)

# CPU time (user + system) of the process in seconds.
cpu_seconds() {
    if [ "$os" = Linux ]; then
        hz=$(getconf CLK_TCK)
        # Fields 14 and 15 of /proc/<pid>/stat; the command name (field 2) may hold spaces.
        sed 's/^.*) //' "/proc/$1/stat" | awk -v hz="$hz" '{ printf "%.3f\n", ($12 + $13) / hz }'
    else
        # [[dd-]hh:]mm:ss.cc
        ps -o time= -p "$1" | awk '{
            t = $1; days = 0
            if (index(t, "-")) { split(t, d, "-"); days = d[1]; t = d[2] }
            n = split(t, p, ":"); s = 0
            for (i = 1; i <= n; i++) s = s * 60 + p[i]
            printf "%.3f\n", s + days * 86400
        }'
    fi
}

thread_count() {
    if [ "$os" = Linux ]; then
        awk '/^Threads:/ { print $2 }' "/proc/$1/status"
    else
        ps -M -p "$1" | tail -n +2 | wc -l | tr -d ' '
    fi
}

# The process runs on the pseudo-terminal of `script`: the shell records its pid, sets the
# window size and becomes Affe (exec keeps the pid). `script` ends the session when its input
# ends, so its input is a pipe from a `sleep` that outlives the measurement.
total=$((settle + window + 30))
launcher="stty rows 60 cols 200 2>/dev/null; echo \$\$ >'$work/pid'; exec env TERM=xterm-256color COLORTERM=truecolor AFFE_HEADLESS=1 '$bin' '$work/big.py'"
if [ "$os" = Linux ]; then
    sh -c "echo \$\$ >'$work/feeder'; exec sleep $total" |
        script -q -e -c "$launcher" /dev/null >/dev/null 2>"$work/script.err" &
else
    sh -c "echo \$\$ >'$work/feeder'; exec sleep $total" |
        script -q /dev/null sh -c "$launcher" >/dev/null 2>"$work/script.err" &
fi
i=0
while [ ! -s "$work/pid" ] && [ "$i" -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
done
pid=$(cat "$work/pid" 2>/dev/null || true)
if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
    echo "idle_cpu: could not start $bin in a pseudo-terminal (skipping)" >&2
    cat "$work/script.err" >&2 2>/dev/null || true
    exit 2
fi

echo "idle_cpu: pid $pid, $lines lines, settling for ${settle}s, then a ${window}s idle window"
sleep "$settle"
if ! kill -0 "$pid" 2>/dev/null; then
    echo "idle_cpu: the process exited early" >&2
    exit 1
fi
cpu0=$(cpu_seconds "$pid")
t0=$(now)
sleep "$window"
cpu1=$(cpu_seconds "$pid")
t1=$(now)
threads=$(thread_count "$pid")

result=$(awk -v c0="$cpu0" -v c1="$cpu1" -v t0="$t0" -v t1="$t1" -v max="$threshold" 'BEGIN {
    wall = t1 - t0
    cpu = c1 - c0
    pct = wall > 0 ? 100 * cpu / wall : 0
    printf "%.3f %.3f %.3f %s\n", cpu, wall, pct, (pct <= max ? "ok" : "high")
}')
set -- $result
echo "idle_cpu: ${1}s of CPU in ${2}s of wall time = ${3}% of one core, $threads threads"
if [ "$4" = ok ]; then
    echo "idle_cpu: PASS (threshold ${threshold}%)"
else
    echo "idle_cpu: FAIL (above the threshold of ${threshold}%)" >&2
    exit 1
fi

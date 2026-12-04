#!/usr/bin/env bash
# In-app viewport benchmark on Linux under a virtual screen (software Vulkan: no real GPU numbers).
#   scripts/bench-app.sh <out.jsonl> [sizes...]      (default sizes: 100000 500000 1000000 5000000 10000000)
# Env: SAGE_BIN (default target/release/sage), SAGE_BENCH_SCENARIOS (comma list), SAGE_BENCH_FRAMES, SAGE_BENCH_SECS.
# Needs xvfb, xdotool and mesa-vulkan-drivers. On a real machine just run: SAGE_BENCH=1000000 sage
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?usage: bench-app.sh <out.jsonl> [sizes...]}; shift || true
sizes=("$@"); [ ${#sizes[@]} -gt 0 ] || sizes=(100000 500000 1000000 5000000 10000000)
bin=${SAGE_BIN:-target/release/sage}
export DISPLAY=:99 VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}
rm -f /tmp/.X99-lock /tmp/.X11-unix/X99
Xvfb :99 -screen 0 1600x900x24 >/dev/null 2>&1 & xpid=$!
home=$(mktemp -d)
trap 'kill $xpid 2>/dev/null || true; rm -rf "$home"' EXIT
sleep 1
: > "$out"
for n in "${sizes[@]}"; do
  log="$home/run.log"
  HOME="$home" SAGE_BENCH=$n timeout "${SAGE_BENCH_TIMEOUT:-900}" "$bin" >"$log" 2>&1 & app=$!
  # The window draws black (and may never ask for a frame) until it is resized once.
  for _ in $(seq 1 100); do
    w=$(xdotool search --name '^(\* )?(Sage|Untitled.*)' 2>/dev/null | head -n1 || true)
    [ -n "$w" ] && break; sleep 0.2
  done
  [ -n "${w:-}" ] && { sleep 2; xdotool windowsize "$w" 1580 880; sleep 2; xdotool windowsize "$w" 1600 900; } || true
  rc=0; wait $app || rc=$?
  grep '^{' "$log" | tee -a "$out" || true
  if [ $rc -ne 0 ] || grep -q 'panicked' "$log"; then
    echo "{\"polygons_requested\":$n,\"failed\":true,\"exit\":$rc}" | tee -a "$out"
    grep -m3 -A6 'panicked\|rror' "$log" >&2 || true
  fi
done

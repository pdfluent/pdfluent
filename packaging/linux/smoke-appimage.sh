#!/usr/bin/env bash
# Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
#
# This software is proprietary. The PDFluent application is free to use,
# including for commercial purposes. Redistribution, or extraction or reuse
# of its components (including the embedded PDF engine), requires a licence.
# See https://pdfluent.com/license for terms.
#
# Headless open check for a Linux AppImage (#1044):
#
#   packaging/linux/smoke-appimage.sh <PDFluent.AppImage> <file.pdf> [timeout-seconds]
#
# Starts the AppImage under xvfb-run with the PDF as its launch argument, in a
# throwaway HOME so it neither reads nor writes the data of an installed copy,
# and waits for the app's own log (<XDG_DATA_HOME>/com.pdfluent.app/logs/
# PDFluent.log) to carry two lines: "open_pdf: document parsed OK", written by
# the backend after the frontend asked it to open the file and the engine
# parsed it, and "perf first_paint", reported by the frontend once the first
# page canvas was drawn. Together they prove the web view started, the
# frontend loaded, the PDF reached the engine and a page was rendered into the
# window. Nothing here compares pixels.
#
# Exit 0: both marks were seen and the process was still running.
# Exit 1: refused, crashed, or no mark before the timeout; the log tail is printed.
#
# Container notes: there is no FUSE, so the AppImage runs extracted
# (APPIMAGE_EXTRACT_AND_RUN=1). WebKitGTK's bubblewrap sandbox cannot start in
# an unprivileged container, so this check turns it off for the run it starts;
# a shipped launch keeps it. Rendering is forced to software (no GPU).
set -euo pipefail

app="${1:?usage: smoke-appimage.sh <AppImage> <file.pdf> [timeout-seconds]}"
pdf="${2:?usage: smoke-appimage.sh <AppImage> <file.pdf> [timeout-seconds]}"
limit="${3:-90}"

[ -f "$app" ] || { echo "FAIL smoke: no AppImage at $app"; exit 1; }
[ -f "$pdf" ] || { echo "FAIL smoke: no PDF at $pdf"; exit 1; }
command -v xvfb-run >/dev/null || { echo "FAIL smoke: xvfb-run is not installed (packaging/linux/install-build-deps.sh)"; exit 1; }

app="$(cd "$(dirname "$app")" && pwd)/$(basename "$app")"
pdf="$(cd "$(dirname "$pdf")" && pwd)/$(basename "$pdf")"
chmod +x "$app"

work="$(mktemp -d "${TMPDIR:-/tmp}/pdfluent-smoke.XXXXXX")"
pid=""
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    sleep 2
    kill -9 "$pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/home" "$work/data" "$work/config" "$work/cache" "$work/run"
chmod 700 "$work/run"
log="$work/data/com.pdfluent.app/logs/PDFluent.log"
out="$work/stdout.log"

(
  cd "$work"
  HOME="$work/home" \
  XDG_DATA_HOME="$work/data" \
  XDG_CONFIG_HOME="$work/config" \
  XDG_CACHE_HOME="$work/cache" \
  XDG_RUNTIME_DIR="$work/run" \
  APPIMAGE_EXTRACT_AND_RUN=1 \
  LIBGL_ALWAYS_SOFTWARE=1 \
  WEBKIT_DISABLE_DMABUF_RENDERER=1 \
  WEBKIT_DISABLE_COMPOSITING_MODE=1 \
  WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 \
  exec xvfb-run -a -s "-screen 0 1280x900x24" "$app" "$pdf"
) >"$out" 2>&1 &
pid=$!

seen=""
for _ in $(seq 1 "$limit"); do
  if [ -f "$log" ] && grep -q "open_pdf: document parsed OK" "$log" && grep -q "perf first_paint" "$log"; then seen=1; break; fi
  if [ -f "$log" ] && grep -q "open_pdf: refused" "$log"; then break; fi
  kill -0 "$pid" 2>/dev/null || break
  sleep 1
done

alive=""
if kill -0 "$pid" 2>/dev/null; then alive=1; fi

echo "--- app log ($log)"
[ -f "$log" ] && tail -n 40 "$log" || echo "(no log written)"
echo "--- stdout/stderr (last 40 lines)"
tail -n 40 "$out" || true

if [ -n "$seen" ] && [ -n "$alive" ]; then
  echo "PASS smoke: $(basename "$app") started, parsed $(basename "$pdf") and painted its first page"
  exit 0
fi
if [ -n "$seen" ]; then
  echo "FAIL smoke: the PDF was opened but the process had exited by the time it was checked"
  exit 1
fi
echo "FAIL smoke: no 'open_pdf: document parsed OK' and 'perf first_paint' within ${limit}s (process running: ${alive:-no})"
exit 1

#!/usr/bin/env bash
# Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
#
# This software is proprietary. The PDFluent application is free to use,
# including for commercial purposes. Redistribution, or extraction or reuse
# of its components (including the embedded PDF engine), requires a licence.
# See https://pdfluent.com/license for terms.
#
# measure.sh — measure open/render and Office export on the golden documents,
# write a ratchet run file, and judge it against the baseline. S6 of the
# release suite runs this; it also runs on its own:
#
#   scripts/quality/suite/axes/measure.sh --repo <root> --work <dir> --machine <class> \
#       [--commit <sha>] [--runs 5] [--docs <dir>] [--set <name>]
#
# Writes into <work>:
#   axes/raw.ndjson        what axes-measure printed, one line per invocation
#   axes/run.json          the run file (scripts/quality/ratchet.py format)
#   probes/axes_summary.out  per-capability numbers for the report rows
#   probes/axes_<cap>.out/.rc  ratchet's verdict per capability
#
# The measurer is built from this checkout with src-tauri's own lock file and
# target directory, so the engine it calls is the engine the editor locks.
# PDFLUENT_AXES_BIN points at a prebuilt measurer instead (and is how the
# suite's own cases run without a Rust toolchain).
#
# Exit 0 when it measured (whatever the ratchet said: the verdict is in the
# probes), 3 when it could not measure; the reason is on stderr and in
# <work>/probes/axes_gap.out.
set -uo pipefail

AXES_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO=""; WORK=""; MACHINE=""; COMMIT=""; RUNS="${PDFLUENT_AXES_RUNS:-5}"; DOCS=""; SET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) REPO="$2"; shift 2 ;;
    --work) WORK="$2"; shift 2 ;;
    --machine) MACHINE="$2"; shift 2 ;;
    --commit) COMMIT="$2"; shift 2 ;;
    --runs) RUNS="$2"; shift 2 ;;
    --docs) DOCS="$2"; shift 2 ;;
    --set) SET="$2"; shift 2 ;;
    *) echo "measure.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
[ -n "${REPO}" ] && [ -n "${WORK}" ] && [ -n "${MACHINE}" ] || { echo "measure.sh: --repo, --work and --machine are required" >&2; exit 2; }
DOCS="${DOCS:-${REPO}/src-tauri/tests/golden}"
mkdir -p "${WORK}/axes/out" "${WORK}/probes"

gap() { printf '%s\n' "$1" > "${WORK}/probes/axes_gap.out"; echo "SKIPPED (not a pass): axes — $1" >&2; exit 3; }

# Where the seam ran, in the ratchet's platform vocabulary. Not --platform:
# the fake driver and the Windows ssh lane would both misname it.
case "$(uname -s)" in
  Darwin) PLAT=darwin ;;
  Linux) PLAT=linux ;;
  MINGW*|MSYS*|CYGWIN*) PLAT=windows ;;
  *) gap "unknown host system $(uname -s); no platform to file the numbers under" ;;
esac

shopt -s nullglob
pdfs=("${DOCS}"/*.pdf)
shopt -u nullglob
[ "${#pdfs[@]}" -gt 0 ] || gap "no documents in ${DOCS}"

BIN="${PDFLUENT_AXES_BIN:-}"
if [ -z "${BIN}" ]; then
  command -v cargo >/dev/null 2>&1 || gap "cargo is not on PATH, so the measuring seam could not be built (set PDFLUENT_AXES_BIN to a prebuilt axes-measure)"
  [ -f "${REPO}/src-tauri/Cargo.lock" ] || gap "src-tauri/Cargo.lock is missing; the measurer is only meaningful against the editor's own lock"
  # The editor crate embeds the frontend at compile time (tauri::generate_context!),
  # so a checkout without dist/ cannot build the seam. On a release host the
  # build that produced the artefact left it there.
  [ -d "${REPO}/dist" ] || gap "dist/ is missing, and the editor crate the seam links embeds it at compile time; run npm run build first"
  cp "${REPO}/src-tauri/Cargo.lock" "${AXES_DIR}/measure/Cargo.lock"
  export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${REPO}/src-tauri/target}"
  if ! cargo build --release --quiet --manifest-path "${AXES_DIR}/measure/Cargo.toml" > "${WORK}/axes/build.log" 2>&1; then
    gap "building the measuring seam failed: $(grep -m1 -E '^error' "${WORK}/axes/build.log" || tail -n 1 "${WORK}/axes/build.log")"
  fi
  BIN="${CARGO_TARGET_DIR}/release/axes-measure"
  [ -x "${BIN}" ] || BIN="${BIN}.exe"
fi
[ -x "${BIN}" ] || gap "no measurer at ${BIN}"

: > "${WORK}/axes/raw.ndjson"
for pdf in "${pdfs[@]}"; do
  doc="$(basename "${pdf}" .pdf)"
  # One process per measurement: peak RSS is per process. A crash or an abort
  # is a document that did not complete, written as such, not a gap.
  if ! line="$("${BIN}" open "${pdf}" "${RUNS}" 2>"${WORK}/axes/${doc}.open.err")" || [ -z "${line}" ]; then
    line="$(node -e 'const [d,e]=process.argv.slice(1);console.log(JSON.stringify({kind:"open",doc:d,completes:false,error:e,speed_ms:[],pages_rendered:0,nonblank_pages:0,words:null,peak_rss_kib:null}))' \
      "${doc}" "measurer exited without a result: $(tail -n 1 "${WORK}/axes/${doc}.open.err" 2>/dev/null)")"
  fi
  printf '%s\n' "${line}" >> "${WORK}/axes/raw.ndjson"
  for fmt in docx xlsx pptx; do
    out="${WORK}/axes/out/${doc}.${fmt}"
    if ! line="$("${BIN}" export "${pdf}" "${fmt}" "${out}" "${RUNS}" 2>"${WORK}/axes/${doc}.${fmt}.err")" || [ -z "${line}" ]; then
      line="$(node -e 'const [d,f,e]=process.argv.slice(1);console.log(JSON.stringify({kind:"export",format:f,doc:d,completes:false,error:e,speed_ms:[],out:null,out_bytes:null}))' \
        "${doc}" "${fmt}" "measurer exited without a result: $(tail -n 1 "${WORK}/axes/${doc}.${fmt}.err" 2>/dev/null)")"
    fi
    printf '%s\n' "${line}" >> "${WORK}/axes/raw.ndjson"
  done
done

LOAD1="$( (sysctl -n vm.loadavg 2>/dev/null | awk '{print $2}') || true)"
[ -n "${LOAD1}" ] || LOAD1="$(awk '{print $1}' /proc/loadavg 2>/dev/null || true)"
SDK_REV="$(sed -n 's/.*rev = "\([0-9a-f]\{7,40\}\)".*/\1/p' "${REPO}/src-tauri/Cargo.toml" 2>/dev/null | head -n 1)"
node "${AXES_DIR}/assemble.mjs" --raw "${WORK}/axes/raw.ndjson" --out "${WORK}/axes/run.json" \
  --summary "${WORK}/probes/axes_summary.out" --platform "${PLAT}" --machine "${MACHINE}" \
  --commit "${COMMIT:-$(git -C "${REPO}" rev-parse HEAD 2>/dev/null)}" \
  --set "${SET:-golden-${#pdfs[@]}}" --sdk-rev "${SDK_REV}" --load1 "${LOAD1}" \
  || gap "assembling the run file failed"
echo 0 > "${WORK}/probes/axes_summary.rc"

# One ratchet call per capability, so each gets its own row and its own exit
# code. PDFLUENT_QUALITY_ROOT, when set, is honoured by the ratchet itself.
for cap in open_render export_docx export_xlsx export_pptx; do
  python3 "${REPO}/scripts/quality/ratchet.py" --capability "${cap}" --run "${WORK}/axes/run.json" \
    > "${WORK}/probes/axes_${cap}.out" 2>&1
  echo $? > "${WORK}/probes/axes_${cap}.rc"
done
exit 0

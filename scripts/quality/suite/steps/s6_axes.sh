# Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
#
# This software is proprietary. The PDFluent application is free to use,
# including for commercial purposes. Redistribution, or extraction or reuse
# of its components (including the embedded PDF engine), requires a licence.
# See https://pdfluent.com/license for terms.
#
# S6 — open/render and Office export, as four axes each, against the baseline
# (#1023). Until this step the release suite proved the artefact opens one
# document and quits; nothing measured how fast it renders, what that costs, or
# whether a .docx it exports is still a package Word can read.
#
# What it measures is the engine through the editor's own calls, built from the
# checkout S0 tied to the artefact's version (axes/measure.sh), not the
# installed binary: the artefact has no headless entry point, and timing a
# window is timing the window server. The report row says which commit was
# measured so the two can be told apart.
#
# Where the numbers come from is the driver's call (driver_axes_where):
#   here      measure on this machine (the default; macOS, the Windows CI lane)
#   fixture   the driver stages the probes itself (the fake driver)
#   skip:<r>  this lane cannot measure; a SKIPPED row says why

AXES_CAPS="open_render export_docx export_xlsx export_pptx"

step_s6() {
  local where="here" cap checks=""
  if command -v driver_axes_where >/dev/null 2>&1; then where="$(driver_axes_where)"; fi
  case "${where}" in
    fixture) driver_axes_stage || true ;;
    skip:*) skip_row S6 axes axes "${where#skip:}"; return 0 ;;
    here)
      bash "${SUITE_DIR}/axes/measure.sh" --repo "${REPO_ROOT}" --work "${WORK}" \
        --machine "${MACHINE}" --commit "${COMMIT:-}" || true
      if [ -s "${WORK}/probes/axes_gap.out" ]; then
        skip_row S6 axes axes "$(head -n 1 "${WORK}/probes/axes_gap.out")"
        return 0
      fi
      # The run file outlives the work directory: it is what bless.sh takes.
      if [ -f "${WORK}/axes/run.json" ]; then
        mkdir -p "${REPORT_DIR:-quality/reports}/axes"
        cp "${WORK}/axes/run.json" "${REPORT_DIR:-quality/reports}/axes/$(node -p 'require(process.argv[1]).run_id' "${WORK}/axes/run.json" 2>/dev/null || echo run).json" 2>/dev/null || true
      fi
      ;;
    *) skip_row S6 axes axes "driver_axes_where answered '${where}', which is not here, fixture or skip:<reason>"; return 0 ;;
  esac
  for cap in ${AXES_CAPS}; do checks="${checks}${checks:+,}axes:${cap}"; done
  judge "${checks}"
}

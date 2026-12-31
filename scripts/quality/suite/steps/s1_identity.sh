# Copyright (c) 2026 Innovation Trigger B.V.
#
# SPDX-License-Identifier: MIT
#
# S1 — artefact identity and signature chain. What the bytes are, who signed
# them, and whether the operating system agrees.

step_s1() {
  driver_s1_probes 2>/dev/null || true
  local checks; checks="$(driver_s1_checks)"
  [ -n "${checks}" ] || { skip_row S1 identity artefact "this driver produced no identity probes"; return 0; }
  judge "${checks}"
}

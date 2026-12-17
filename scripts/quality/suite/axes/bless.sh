#!/usr/bin/env bash
# Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
#
# This software is proprietary. The PDFluent application is free to use,
# including for commercial purposes. Redistribution, or extraction or reuse
# of its components (including the embedded PDF engine), requires a licence.
# See https://pdfluent.com/license for terms.
#
# bless.sh — accept an S6 run as the open/render and Office export baseline.
#
#   scripts/quality/suite/axes/bless.sh <run.json> <ticket>
#
# The run file is the one S6 copies to <report-dir>/axes/<run_id>.json. This is
# scripts/quality/ratchet.py --bless for each of the four capabilities, in one
# command so a floor is never blessed for three of them and forgotten for the
# fourth.
#
# Writes quality/axes/{open_render,export_docx,export_xlsx,export_pptx}.tsv.
# Commit them on their own, naming the ticket (docs/QUALITY_ROUNDS.md).
set -euo pipefail
RUN="${1:?run file}"; TICKET="${2:?ticket}"
RATCHET="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/ratchet.py"
for cap in open_render export_docx export_xlsx export_pptx; do
  python3 "${RATCHET}" --capability "${cap}" --run "${RUN}" --bless --ticket "${TICKET}"
done

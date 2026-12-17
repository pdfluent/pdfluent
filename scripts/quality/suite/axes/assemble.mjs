#!/usr/bin/env node
// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// assemble.mjs — turn what axes-measure printed into a run file the ratchet
// reads (scripts/quality/ratchet.py, the same format golden_axes writes), plus
// a per-capability summary the report row carries.
//
//   node assemble.mjs --raw <raw.ndjson> --out <run.json> --summary <summary.json> \
//       --platform darwin|windows|linux --machine <class> --commit <sha> \
//       --set <corpus> --sdk-rev <rev> [--load1 <n>]
//
// Four axes per capability (docs/QUALITY_ROUNDS.md):
//
//   open_render     completes  open + render every page at 1x, the editor's path
//                   speed      p50/p95 over the runs
//                   fidelity   pages_rendered (share of pages that rendered) and
//                              nonblank_pages (pages with any ink)
//                   peak_rss_mib what it cost -- output size does not apply to
//                              opening. Recorded and shown, NOT ratcheted: the
//                              ratchet's size axis has no absolute tolerance, and
//                              peak RSS moved 17 % between two identical runs on
//                              one machine (2026-12-17). size_ratio stays null.
//   export_<fmt>    completes  the converter returned and wrote a file
//   (docx/xlsx/pptx) speed     conversion only; opening is the other capability
//                   fidelity   package_valid (office_package.mjs: zip, XML,
//                              content types, relationships, required parts) and
//                              words_retained (words in the package / words the
//                              engine extracts from the PDF, capped at 1)
//                   size_ratio output bytes / input bytes

import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { isMainModule } from "../../../lib/main-module.mjs";
import { checkPackage } from "./office_package.mjs";

export const FORMATS = ["docx", "xlsx", "pptx"];
export const CAPABILITIES = ["open_render", ...FORMATS.map((f) => `export_${f}`)];

const round = (v, places = 4) => (v === null || v === undefined || !Number.isFinite(v) ? null : Number(v.toFixed(places)));

function percentile(values, pct) {
  const s = [...values].sort((a, b) => a - b);
  if (!s.length) return null;
  if (s.length === 1) return s[0];
  const pos = ((s.length - 1) * pct) / 100;
  const lo = Math.floor(pos);
  const hi = Math.min(lo + 1, s.length - 1);
  return s[lo] * (1 - (pos - lo)) + s[hi] * (pos - lo);
}

/** One open line -> the open_render entry of the run file. */
export function openEntry(line) {
  if (!line.completes) {
    return { completes: false, speed_ms: [], fidelity: { pages_rendered: 0, nonblank_pages: 0 }, size_ratio: null, peak_rss_mib: null, error: line.error ?? "did not complete" };
  }
  const pages = Number(line.pages) || 0;
  return {
    completes: true,
    speed_ms: line.speed_ms,
    fidelity: {
      pages_rendered: pages ? round(line.pages_rendered / pages) : 1,
      nonblank_pages: line.nonblank_pages,
    },
    size_ratio: null,
    // null where the platform gave none (Windows today): visible, not a zero.
    peak_rss_mib: line.peak_rss_kib === null || line.peak_rss_kib === undefined ? null : round(line.peak_rss_kib / 1024, 1),
    pages,
  };
}

/**
 * One export line -> the export_<fmt> entry. `pdfWords` comes from the open
 * line for the same document; `read` reads the exported file.
 */
export function exportEntry(line, pdfWords, read = readFileSync) {
  if (!line.completes || !line.out) {
    return { completes: false, speed_ms: [], fidelity: { package_valid: 0, words_retained: 0 }, size_ratio: null, error: line.error ?? "did not complete" };
  }
  let check;
  try {
    check = checkPackage(read(line.out), line.format);
  } catch (e) {
    check = { valid: false, problems: [`could not read ${line.out}: ${String(e.message).split("\n")[0]}`], words: 0 };
  }
  // A PDF with no extractable words has nothing to lose; one the engine could
  // not even open has no reference, and the row says so rather than inventing 1.
  const retained = pdfWords === null || pdfWords === undefined
    ? null
    : pdfWords === 0 ? 1 : Math.min(1, check.words / pdfWords);
  return {
    completes: true,
    speed_ms: line.speed_ms,
    fidelity: { package_valid: check.valid ? 1 : 0, words_retained: round(retained) },
    size_ratio: line.bytes ? round(line.out_bytes / line.bytes) : null,
    problems: check.problems,
    words: check.words,
  };
}

/** Build the run file and the summary from the parsed raw lines. */
export function assembleRun(lines, opts, read = readFileSync) {
  const capabilities = Object.fromEntries(CAPABILITIES.map((c) => [c, {}]));
  const words = {};
  for (const l of lines.filter((x) => x.kind === "open")) {
    capabilities.open_render[l.doc] = openEntry(l);
    words[l.doc] = l.completes ? l.words : null;
  }
  for (const l of lines.filter((x) => x.kind === "export")) {
    if (!FORMATS.includes(l.format)) continue;
    capabilities[`export_${l.format}`][l.doc] = exportEntry(l, words[l.doc], read);
  }
  const date = new Date().toISOString().slice(0, 10);
  const short = String(opts.commit || "unknown").slice(0, 7);
  const run = {
    run_id: `${opts.machine}-${date}-${opts.platform}-${short}-axes`,
    platform: opts.platform,
    machine: opts.machine,
    set: opts.set,
    editor_commit: opts.commit,
    xfa_sdk_rev: opts.sdkRev,
    tools: { measurer: "scripts/quality/suite/axes/measure", package_check: "scripts/quality/suite/axes/office_package.mjs" },
    load_1min: opts.load1 === undefined || opts.load1 === null || opts.load1 === "" ? null : Number(opts.load1),
    capabilities,
  };
  return { run, summary: summarise(capabilities) };
}

/** What a report row shows for one capability: counts and the corpus spread. */
export function summarise(capabilities) {
  const out = {};
  for (const [cap, docs] of Object.entries(capabilities)) {
    const entries = Object.entries(docs);
    const p50s = entries.filter(([, e]) => e.completes).map(([, e]) => percentile(e.speed_ms, 50));
    const p95s = entries.filter(([, e]) => e.completes).map(([, e]) => percentile(e.speed_ms, 95));
    const s = {
      documents: entries.length,
      completed: entries.filter(([, e]) => e.completes).length,
      speed_p50_ms_median: round(percentile(p50s, 50), 1),
      speed_p95_ms_max: round(p95s.length ? Math.max(...p95s) : null, 1),
    };
    const metrics = new Set(entries.flatMap(([, e]) => Object.keys(e.fidelity ?? {})));
    for (const m of [...metrics].sort()) {
      const vals = entries.map(([, e]) => e.fidelity[m]).filter((v) => typeof v === "number");
      s[`${m}_min`] = vals.length ? Math.min(...vals) : null;
    }
    const field = cap === "open_render" ? "peak_rss_mib" : "size_ratio";
    const sizes = entries.map(([, e]) => e[field]).filter((v) => typeof v === "number");
    s[`${field}_max`] = sizes.length ? Math.max(...sizes) : null;
    const failed = entries.filter(([, e]) => !e.completes).map(([d, e]) => `${d}: ${e.error}`);
    if (failed.length) s.not_completed = failed.slice(0, 5).join("; ");
    const invalid = entries.filter(([, e]) => e.problems?.length).map(([d, e]) => `${d}: ${e.problems[0]}`);
    if (invalid.length) s.invalid_packages = invalid.slice(0, 5).join("; ");
    out[cap] = s;
  }
  return out;
}

function cli() {
  const args = {};
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i += 2) args[argv[i].replace(/^--/, "")] = argv[i + 1];
  for (const k of ["raw", "out", "summary", "platform", "machine"]) {
    if (!args[k]) { console.error(`assemble: --${k} is required`); return 2; }
  }
  const lines = [];
  if (existsSync(args.raw)) {
    for (const [n, l] of readFileSync(args.raw, "utf8").split("\n").entries()) {
      if (!l.trim()) continue;
      try { lines.push(JSON.parse(l)); }
      catch { console.error(`assemble: line ${n + 1} of ${args.raw} is not JSON: ${l.slice(0, 80)}`); return 2; }
    }
  }
  const { run, summary } = assembleRun(lines, {
    platform: args.platform, machine: args.machine, commit: args.commit ?? "",
    set: args.set ?? "golden", sdkRev: args["sdk-rev"] ?? "", load1: args.load1,
  });
  writeFileSync(args.out, JSON.stringify(run, null, 2) + "\n", "utf8");
  writeFileSync(args.summary, JSON.stringify(summary, null, 2) + "\n", "utf8");
  return 0;
}

if (isMainModule(import.meta.url)) process.exitCode = cli();

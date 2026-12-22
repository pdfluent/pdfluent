// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// S6 of the release suite: open/render and Office export as four axes each,
// held to a baseline (#1023).
//
// Three layers, each tested where it can fail:
//   - office_package.mjs: is an exported package still a package. Built here
//     byte by byte, so every way it can break is one deliberate change.
//   - assemble.mjs + ratchet.py + bless.sh: a measurement becomes a run file,
//     the run file a floor, and the next run is held to it, both ways.
//   - steps/s6_axes.sh + the fake driver + judge.mjs: what a ratchet answer
//     means for a release row. A run with no floor is SKIPPED, never PASS.
//
// None of it needs the private corpus or a Rust toolchain: the measurer is a
// stub with the real one's output contract, and the quality root is a temp
// tree, which is the seam ratchet.py already offers its own tests.

import { describe, it, expect, beforeAll } from "vitest";
import { deflateRawSync } from "node:zlib";
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { checkPackage, crc32, readZip, xmlProblem } from "../../scripts/quality/suite/axes/office_package.mjs";
import { assembleRun, exportEntry, openEntry } from "../../scripts/quality/suite/axes/assemble.mjs";
import { judgeAxes } from "../../scripts/quality/suite/judge.mjs";

const REPO = process.cwd();
const SUITE = path.join(REPO, "scripts", "quality", "suite");

// ── a zip writer, small enough to read ─────────────────────────────────────────
function zip(files: Record<string, string | Buffer>): Buffer {
  const locals: Buffer[] = [];
  const central: Buffer[] = [];
  let offset = 0;
  for (const [name, body] of Object.entries(files)) {
    const data = Buffer.isBuffer(body) ? body : Buffer.from(body, "utf8");
    const packed = deflateRawSync(data);
    const n = Buffer.from(name, "utf8");
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(8, 8);
    lh.writeUInt32LE(crc32(data), 14); lh.writeUInt32LE(packed.length, 18); lh.writeUInt32LE(data.length, 22);
    lh.writeUInt16LE(n.length, 26);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(8, 10);
    ch.writeUInt32LE(crc32(data), 16); ch.writeUInt32LE(packed.length, 20); ch.writeUInt32LE(data.length, 24);
    ch.writeUInt16LE(n.length, 28); ch.writeUInt32LE(offset, 42);
    locals.push(lh, n, packed);
    central.push(ch, n);
    offset += 30 + n.length + packed.length;
  }
  const cd = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(Object.keys(files).length, 8); end.writeUInt16LE(Object.keys(files).length, 10);
  end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

const CT = (overrides: string[]) =>
  `<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">` +
  `<Default Extension="xml" ContentType="application/xml"/>` +
  overrides.map((p) => `<Override PartName="/${p}" ContentType="application/xml"/>`).join("") + `</Types>`;
const RELS = (target: string) =>
  `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
  `<Relationship Id="rId1" Type="t" Target="${target}"/></Relationships>`;

function docxParts(text = "Hello wor", tail = "ld again &amp; again"): Record<string, string> {
  return {
    "[Content_Types].xml": CT(["word/document.xml"]),
    "_rels/.rels": RELS("word/document.xml"),
    "word/document.xml":
      `<?xml version="1.0"?><w:document xmlns:w="w"><w:body>` +
      `<w:p><w:r><w:t>${text}</w:t></w:r><w:r><w:t xml:space="preserve">${tail}</w:t></w:r></w:p>` +
      `<w:p><w:r><w:t>second</w:t><w:tab/><w:t>paragraph</w:t></w:r></w:p></w:body></w:document>`,
    "word/_rels/document.xml.rels": RELS("styles.xml"),
    "word/styles.xml": `<w:styles xmlns:w="w"/>`,
  };
}
const docx = (parts = docxParts()) => zip(parts);

function xlsx(): Buffer {
  return zip({
    "[Content_Types].xml": CT(["xl/workbook.xml", "xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"]),
    "_rels/.rels": RELS("xl/workbook.xml"),
    "xl/workbook.xml": `<workbook><sheets><sheet name="a" r:id="rId1"/></sheets></workbook>`,
    "xl/_rels/workbook.xml.rels": RELS("worksheets/sheet1.xml"),
    "xl/sharedStrings.xml": `<sst><si><t>Total due</t></si><si><r><t>EU</t></r><r><t>R</t></r></si></sst>`,
    "xl/worksheets/sheet1.xml":
      `<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>12.5</v></c>` +
      `<c r="C1" t="s"><v>1</v></c><c r="D1" t="inlineStr"><is><t>inline cell</t></is></c><c r="E1"/></row></sheetData></worksheet>`,
  });
}

function pptx(): Buffer {
  return zip({
    "[Content_Types].xml": CT(["ppt/presentation.xml", "ppt/slides/slide1.xml"]),
    "_rels/.rels": RELS("ppt/presentation.xml"),
    "ppt/presentation.xml": `<p:presentation xmlns:p="p"/>`,
    "ppt/_rels/presentation.xml.rels": RELS("slides/slide1.xml"),
    "ppt/slides/slide1.xml": `<p:sld xmlns:p="p" xmlns:a="a"><a:p><a:r><a:t>one</a:t></a:r><a:br/><a:r><a:t>two three</a:t></a:r></a:p></p:sld>`,
    "ppt/slides/_rels/slide1.xml.rels": RELS("../media/missing-is-fine-when-external.png").replace("/>", ` TargetMode="External"/>`),
  });
}

describe("office_package: an exported package is still a package", () => {
  it("accepts a well-formed docx and counts its words the way the PDF's are counted", () => {
    const r = checkPackage(docx(), "docx");
    expect(r.problems).toEqual([]);
    expect(r.valid).toBe(true);
    // "Hello wor" + "ld again & again" is one paragraph of runs: Hello world again & again
    // then "second<tab>paragraph" -> 5 + 2.
    expect(r.words).toBe(7);
  });

  it("reads xlsx cells through the shared strings, inline strings and numbers", () => {
    const r = checkPackage(xlsx(), "xlsx");
    expect(r.problems).toEqual([]);
    // "Total due", "12.5", "EUR", "inline cell"
    expect(r.words).toBe(6);
  });

  it("reads pptx slide text and ignores an external relationship", () => {
    const r = checkPackage(pptx(), "pptx");
    expect(r.problems).toEqual([]);
    expect(r.words).toBe(3);
  });

  it("refuses a truncated archive", () => {
    const b = docx();
    const r = checkPackage(b.subarray(0, b.length - 30), "docx");
    expect(r.valid).toBe(false);
    expect(r.problems.join(" ")).toMatch(/end-of-central-directory|truncated|past/);
  });

  it("refuses a part whose bytes do not match their CRC", () => {
    const b = Buffer.from(docx());
    // Corrupt the stored CRC of the first central directory entry.
    const first = b.indexOf(Buffer.from([0x50, 0x4b, 0x01, 0x02]));
    expect(first).toBeGreaterThan(0);
    b.writeUInt32LE(b.readUInt32LE(first + 16) ^ 1, first + 16);
    expect(readZip(b).problems.join(" ")).toContain("CRC mismatch");
  });

  it("names each broken rule: missing part, bad XML, dangling content type, dangling relationship", () => {
    const missing = docxParts();
    delete (missing as Record<string, string>)["word/document.xml"];
    expect(checkPackage(zip(missing), "docx").problems.join(" ")).toContain("word/document.xml is missing");

    const bad = { ...docxParts(), "word/styles.xml": `<w:styles><w:style></w:styles>` };
    expect(checkPackage(zip(bad), "docx").problems.join(" ")).toContain("word/styles.xml is not well-formed XML");

    const ct = { ...docxParts(), "[Content_Types].xml": CT(["word/document.xml", "word/numbering.xml"]) };
    expect(checkPackage(zip(ct), "docx").problems.join(" ")).toContain("names word/numbering.xml");

    const rel = { ...docxParts(), "word/_rels/document.xml.rels": RELS("media/image1.png") };
    expect(checkPackage(zip(rel), "docx").problems.join(" ")).toContain("points at word/media/image1.png");

    expect(checkPackage(Buffer.from("not a zip"), "docx").valid).toBe(false);
  });

  it("checks XML well-formedness on the shapes an exporter gets wrong", () => {
    expect(xmlProblem(`<?xml version="1.0"?><a b="1"><c/>text &amp; &#38; &#x26;</a>`)).toBe("");
    expect(xmlProblem(`<a><b></a></b>`)).toMatch(/closes/);
    expect(xmlProblem(`<a>fish & chips</a>`)).toMatch(/entity/);
    expect(xmlProblem(`<a b=1/>`)).toMatch(/attribute/);
    expect(xmlProblem(`<a b="1" b="2"/>`)).toMatch(/repeats/);
    expect(xmlProblem(`<a/><b/>`)).toMatch(/more than one root/);
    expect(xmlProblem(`<a>`)).toMatch(/never closed/);
    expect(xmlProblem(``)).toMatch(/no root/);
    expect(xmlProblem(`<a><![CDATA[x < y & z]]></a>`)).toBe("");
  });
});

describe("assemble: a measurement becomes a run file the ratchet reads", () => {
  it("files open/render with share-of-pages as fidelity and peak RSS beside it, not ratcheted", () => {
    const e = openEntry({ kind: "open", doc: "d", completes: true, pages: 4, pages_rendered: 4, nonblank_pages: 3, words: 10, speed_ms: [5, 6], peak_rss_kib: 65536 });
    expect(e).toMatchObject({ completes: true, fidelity: { pages_rendered: 1, nonblank_pages: 3 }, size_ratio: null, peak_rss_mib: 64 });
    const failed = openEntry({ kind: "open", doc: "d", completes: false, error: "open: bad xref", speed_ms: [] });
    expect(failed).toMatchObject({ completes: false, fidelity: { pages_rendered: 0, nonblank_pages: 0 }, size_ratio: null, peak_rss_mib: null });
  });

  it("scores an export by package validity and words retained, capped at 1", () => {
    const read = () => docx();
    const line = { kind: "export", format: "docx", doc: "d", bytes: 1000, completes: true, speed_ms: [3], out: "x.docx", out_bytes: 400 };
    expect(exportEntry(line, 14, read).fidelity).toEqual({ package_valid: 1, words_retained: 0.5 });
    expect(exportEntry(line, 3, read).fidelity.words_retained).toBe(1);
    expect(exportEntry(line, 0, read).fidelity.words_retained).toBe(1);
    // The PDF did not open: there is no reference to retain words from.
    expect(exportEntry(line, null, read).fidelity.words_retained).toBeNull();
    expect(exportEntry(line, 7, read).size_ratio).toBe(0.4);
    const broken = exportEntry(line, 7, () => Buffer.from("PK\u0003\u0004 truncated"));
    expect(broken.completes).toBe(true);
    expect(broken.fidelity.package_valid).toBe(0);
  });

  it("puts every capability in the run file even when nothing was measured for it", () => {
    const { run, summary } = assembleRun([], { platform: "linux", machine: "m", commit: "abcdef0123", set: "golden-0", sdkRev: "r" });
    expect(Object.keys(run.capabilities)).toEqual(["open_render", "export_docx", "export_xlsx", "export_pptx"]);
    expect(run.run_id).toMatch(/^m-\d{4}-\d{2}-\d{2}-linux-abcdef0-axes$/);
    expect(summary.open_render.documents).toBe(0);
  });
});

describe("judgeAxes: what a ratchet answer means for a release row", () => {
  const summary = { documents: 2, completed: 2, speed_p50_ms_median: 4 };
  const verdict = `{"axes": {"advisory": 0, "findings": 0, "status": 0}}`;
  const probe = (out: string, rc: number) => ({ missing: false, out, rc });

  it("passes when the ratchet held the floor, and carries the corpus numbers", () => {
    const v = judgeAxes(probe(verdict, 0), "open_render", summary);
    expect(v.status).toBe("PASS");
    expect(v.numbers).toMatchObject({ documents: 2, advisory: 0 });
  });

  it("passes with the advisory count when only a speed axis moved on a shared machine", () => {
    const v = judgeAxes(probe(`[open_render] ADVISORY (machine m is not dedicated, load_1min 3): d: speed_p95_ms 1 -> 9 (worse)\n${verdict}`, 0), "open_render", summary);
    expect(v.status).toBe("PASS");
    expect(v.numbers.advisory).toBe(1);
  });

  it("is SKIPPED, not PASS, when there is no floor yet — with the numbers on the row", () => {
    const v = judgeAxes(probe(`[export_docx] SKIPPED (not a pass): no baseline rows for platform darwin; bless a run on darwin to create them\n${verdict}`, 0), "export_docx", summary);
    expect(v.status).toBe("SKIPPED");
    expect(v.reason).toContain("bless.sh");
    expect(v.numbers.documents).toBe(2);
  });

  it("fails with the ratchet's own finding when a floor broke", () => {
    const v = judgeAxes(probe(`[export_pptx] d: fidelity (package_valid) 1.0 -> 0.0 (worse, tolerance None% / 0.0)\n${verdict}`, 1), "export_pptx", summary);
    expect(v.status).toBe("FAIL");
    expect(v.reason).toContain("package_valid");
  });

  it("is SKIPPED when the ratchet could not measure, with its reason", () => {
    const v = judgeAxes(probe("ratchet: cannot measure: unknown machine class 'x'; add it to quality/MACHINES.toml", 2), "open_render", summary);
    expect(v.status).toBe("SKIPPED");
    expect(v.reason).toContain("unknown machine class");
  });

  it("does not let a missing summary or an empty corpus read as a pass", () => {
    expect(judgeAxes(probe(verdict, 0), "open_render", null).status).toBe("FAIL");
    expect(judgeAxes(probe(verdict, 0), "open_render", { documents: 0 }).status).toBe("SKIPPED");
    expect(judgeAxes(probe("", 0), "open_render", summary).status).toBe("FAIL");
  });
});

// ── end to end: stub measurer, temp quality root, the real step and judge ──────

const STUB = `#!/usr/bin/env node
// The real axes-measure's output contract, answered from env.
const fs = require("fs");
const [cmd, pdf, a, b] = process.argv.slice(2);
const doc = require("path").basename(pdf, ".pdf");
const bytes = fs.statSync(pdf).size;
if (cmd === "open") {
  console.log(JSON.stringify({ kind: "open", doc, bytes, completes: true, error: null, pages: 2, pages_rendered: 2,
    nonblank_pages: 2, words: 7, speed_ms: [10, 11, 12], peak_rss_kib: 50000 }));
} else {
  const format = a, out = b;
  const broken = (process.env.STUB_BREAK || "") === format;
  fs.copyFileSync(process.env.STUB_PKG_DIR + "/" + format + (broken ? ".broken" : ""), out);
  console.log(JSON.stringify({ kind: "export", format, doc, bytes, completes: true, error: null,
    speed_ms: [3, 3, 4], out, out_bytes: fs.statSync(out).size }));
}
`;

interface Tree { root: string; bin: string; pkgs: string; }

function qualityRoot(): Tree {
  const root = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-"));
  const golden = path.join(root, "src-tauri", "tests", "golden");
  mkdirSync(golden, { recursive: true });
  mkdirSync(path.join(root, "quality"), { recursive: true });
  const today = new Date().toISOString().slice(0, 10);
  writeFileSync(path.join(root, "quality", "MACHINES.toml"),
    `[test-axes]\ncalibrated_on = "${today}"\ncalibration_valid_days = "30"\ndedicated = "true"\n`);
  const docs = [];
  for (const name of ["alpha", "beta"]) {
    const body = Buffer.from(`%PDF-1.7 ${name}\n`);
    writeFileSync(path.join(golden, `${name}.pdf`), body);
    docs.push({ name, file: `${name}.pdf`, sha256: createHash("sha256").update(body).digest("hex") });
  }
  writeFileSync(path.join(golden, "MANIFEST.json"), JSON.stringify({ documents: docs }));
  const pkgs = path.join(root, "pkgs");
  mkdirSync(pkgs);
  writeFileSync(path.join(pkgs, "docx"), docx());
  writeFileSync(path.join(pkgs, "xlsx"), xlsx());
  writeFileSync(path.join(pkgs, "pptx"), pptx());
  const p = pptx();
  writeFileSync(path.join(pkgs, "pptx.broken"), p.subarray(0, p.length - 40));
  const bin = path.join(root, "axes-measure");
  writeFileSync(bin, STUB);
  chmodSync(bin, 0o755);
  return { root, bin, pkgs };
}

function measure(t: Tree, work: string, extraEnv: Record<string, string> = {}) {
  return spawnSync("bash", [path.join(SUITE, "axes", "measure.sh"), "--repo", REPO, "--work", work,
    "--machine", "test-axes", "--commit", "0123456789", "--runs", "3", "--docs", path.join(t.root, "src-tauri", "tests", "golden")], {
    encoding: "utf8",
    env: { ...process.env, PDFLUENT_AXES_BIN: t.bin, PDFLUENT_QUALITY_ROOT: t.root, STUB_PKG_DIR: t.pkgs, ...extraEnv },
  });
}

const probeOf = (work: string, cap: string) => ({
  out: readFileSync(path.join(work, "probes", `axes_${cap}.out`), "utf8"),
  rc: Number(readFileSync(path.join(work, "probes", `axes_${cap}.rc`), "utf8").trim()),
});

describe("measure.sh + ratchet + bless: a floor is set once and held both ways", () => {
  let t: Tree;
  beforeAll(() => { t = qualityRoot(); });

  it("measures every capability, and with no floor yet the ratchet says so", () => {
    const work = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-work-"));
    const r = measure(t, work);
    expect(r.status, r.stderr).toBe(0);
    const run = JSON.parse(readFileSync(path.join(work, "axes", "run.json"), "utf8"));
    expect(run.platform).toMatch(/^(linux|darwin|windows)$/);
    expect(Object.keys(run.capabilities.export_xlsx).sort()).toEqual(["alpha", "beta"]);
    expect(run.capabilities.export_docx.alpha.fidelity).toEqual({ package_valid: 1, words_retained: 1 });
    expect(run.capabilities.open_render.beta.peak_rss_mib).toBe(48.8);
    expect(run.capabilities.open_render.beta.size_ratio).toBeNull();
    for (const cap of ["open_render", "export_docx", "export_xlsx", "export_pptx"]) {
      const p = probeOf(work, cap);
      expect(p.rc, p.out).toBe(0);
      expect(p.out).toContain("SKIPPED (not a pass): no baseline rows");
    }
  });

  it("blesses a run into quality/axes, one file per capability", () => {
    const work = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-work-"));
    expect(measure(t, work).status).toBe(0);
    const b = spawnSync("bash", [path.join(SUITE, "axes", "bless.sh"), path.join(work, "axes", "run.json"), "1023"], {
      encoding: "utf8", env: { ...process.env, PDFLUENT_QUALITY_ROOT: t.root },
    });
    expect(b.status, b.stdout + b.stderr).toBe(0);
    const tsvs = readdirSync(path.join(t.root, "quality", "axes")).sort();
    expect(tsvs).toEqual(["export_docx.tsv", "export_pptx.tsv", "export_xlsx.tsv", "open_render.tsv"]);
    const open = readFileSync(path.join(t.root, "quality", "axes", "open_render.tsv"), "utf8").split("\n")
      .filter((l) => l && !l.startsWith("#") && !l.startsWith("doc\t"));
    expect(open.length).toBe(4); // two documents x two fidelity metrics
    for (const l of open) expect(l.split("\t")[14]).toBe("#1023 first measurement on this platform");
  });

  it("then holds the next run to that floor: the same numbers pass, a broken pptx fails", () => {
    const same = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-work-"));
    expect(measure(t, same).status).toBe(0);
    for (const cap of ["open_render", "export_docx", "export_xlsx", "export_pptx"]) {
      const p = probeOf(same, cap);
      expect(p.rc, `${cap}: ${p.out}`).toBe(0);
      expect(p.out).not.toContain("SKIPPED");
    }
    const broken = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-work-"));
    expect(measure(t, broken, { STUB_BREAK: "pptx" }).status).toBe(0);
    const p = probeOf(broken, "export_pptx");
    expect(p.rc).toBe(1);
    expect(p.out).toContain("package_valid");
    expect(probeOf(broken, "export_docx").rc).toBe(0);
  });

  it("says it could not measure when there is no measurer, rather than measuring nothing", () => {
    const work = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-work-"));
    const r = measure(t, work, { PDFLUENT_AXES_BIN: path.join(t.root, "no-such-binary") });
    expect(r.status).toBe(3);
    expect(readFileSync(path.join(work, "probes", "axes_gap.out"), "utf8")).toContain("no measurer");
    expect(existsSync(path.join(work, "probes", "axes_open_render.out"))).toBe(false);
  });
});

// The step itself, driven the way release_suite.sh drives it, without S0: the
// preflight needs the private golden set, and what is under test here is S6.
const HARNESS = `
set -uo pipefail
SUITE_DIR="$1"; export WORK="$2" REPO_ROOT="$3" ARTEFACT="$4" MACHINE=test-axes COMMIT=0123456789 REPORT_DIR="$2/reports"
QUEUE="$WORK/judge-queue.tsv"; : > "$QUEUE"; : > "$WORK/steps.ndjson"; mkdir -p "$WORK/probes"
echo '{}' > "$WORK/meta.json"
_flat() { printf '%s' "$1" | tr '\\t\\n' '  '; }
judge() { printf 'J\\t%s\\n' "$(_flat "$1")" >> "$QUEUE"; }
skip_row() { printf 'S\\t%s\\t%s\\t%s\\t%s\\n' "$1" "$2" "$3" "$(_flat "$4")" >> "$QUEUE"; }
. "$SUITE_DIR/drivers/fake.sh"
( . "$SUITE_DIR/steps/s6_axes.sh"; step_s6 ) || true
node "$SUITE_DIR/judge.mjs" --work "$WORK" --queue "$QUEUE" || true
`;

function runStep(probesFrom: string | null, env: Record<string, string> = {}) {
  const dir = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-step-"));
  mkdirSync(path.join(dir, "probes"));
  if (probesFrom) cpSync(probesFrom, path.join(dir, "probes"), { recursive: true });
  for (const [file, body] of Object.entries(env).filter(([k]) => k.startsWith("probe:"))) {
    writeFileSync(path.join(dir, "probes", file.slice(6)), body);
  }
  const artefact = path.join(dir, "artefact.bin");
  writeFileSync(artefact, "x");
  const work = path.join(dir, "work");
  mkdirSync(work);
  const r = spawnSync("bash", ["-c", HARNESS, "harness", SUITE, work, REPO, artefact], {
    encoding: "utf8", env: { ...process.env, ...Object.fromEntries(Object.entries(env).filter(([k]) => !k.startsWith("probe:"))) },
  });
  const rows = existsSync(path.join(work, "steps.ndjson"))
    ? readFileSync(path.join(work, "steps.ndjson"), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l))
    : [];
  return { r, rows, work };
}

describe("steps/s6_axes.sh: one row per capability, in the report's S6", () => {
  const good = path.join(REPO, "tests", "fixtures", "release-suite", "good", "probes");

  it("judges the fixture the fake driver stages: four PASS rows named by capability", () => {
    const { r, rows } = runStep(good);
    expect(rows.map((x) => [x.step, x.id, x.capability, x.status]), r.stderr).toEqual([
      ["S6", "axes:open_render", "open_render", "PASS"],
      ["S6", "axes:export_docx", "export_docx", "PASS"],
      ["S6", "axes:export_xlsx", "export_xlsx", "PASS"],
      ["S6", "axes:export_pptx", "export_pptx", "PASS"],
    ]);
    expect(rows[0].numbers).toMatchObject({ documents: 2, peak_rss_mib_max: 61.3 });
    expect(rows[1].evidence).toEqual(["probes/axes_export_docx.out"]);
  });

  it("turns a withheld probe into SKIPPED, not a pass", () => {
    const { rows } = runStep(good, { FAKE_MISSING_PROBE: "axes_export_xlsx" });
    expect(rows.find((x) => x.id === "axes:export_xlsx")?.status).toBe("SKIPPED");
    expect(rows.find((x) => x.id === "axes:export_docx")?.status).toBe("PASS");
  });

  it("fails the row whose floor the ratchet says broke", () => {
    const { rows } = runStep(good, {
      "probe:axes_export_pptx.out": `[export_pptx] beta: fidelity (words_retained) 0.99 -> 0.4 (worse, tolerance None% / 0.0)\n{"axes": {"status": 1}}\n`,
      "probe:axes_export_pptx.rc": "1\n",
    });
    const row = rows.find((x) => x.id === "axes:export_pptx");
    expect(row?.status).toBe("FAIL");
    expect(row?.reason).toContain("words_retained");
  });

  it("measures for real in the fake lane when asked, and with no floor every row is SKIPPED", () => {
    const t = qualityRoot();
    // The fake lane reads the documents from REPO_ROOT; point measure.sh at the
    // temp tree through the same --docs default by running with that root.
    const repoCopy = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-repo-"));
    mkdirSync(path.join(repoCopy, "scripts", "quality"), { recursive: true });
    cpSync(path.join(REPO, "scripts", "quality", "ratchet.py"), path.join(repoCopy, "scripts", "quality", "ratchet.py"));
    cpSync(path.join(t.root, "src-tauri"), path.join(repoCopy, "src-tauri"), { recursive: true });
    execFileSync("git", ["init", "-q"], { cwd: repoCopy });
    const dir = mkdtempSync(path.join(tmpdir(), "pdfluent-axes-step-"));
    const work = path.join(dir, "work");
    mkdirSync(work);
    const r = spawnSync("bash", ["-c", HARNESS, "harness", SUITE, work, repoCopy, path.join(dir, "artefact.bin")], {
      encoding: "utf8",
      env: { ...process.env, PDFLUENT_AXES_MEASURE: "1", PDFLUENT_AXES_BIN: t.bin, PDFLUENT_QUALITY_ROOT: t.root, STUB_PKG_DIR: t.pkgs },
    });
    const rows = readFileSync(path.join(work, "steps.ndjson"), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
    expect(rows.map((x) => x.status), r.stderr).toEqual(["SKIPPED", "SKIPPED", "SKIPPED", "SKIPPED"]);
    expect(rows[0].reason).toContain("no baseline rows");
    expect(rows[0].numbers.documents).toBe(2);
    // The run file is kept beside the reports, for bless.sh.
    expect(readdirSync(path.join(work, "reports", "axes")).length).toBe(1);
  });

  it("says why when the lane cannot measure at all", () => {
    const { rows } = runStep(good, { PDFLUENT_AXES_MEASURE: "1", PDFLUENT_AXES_BIN: "/nonexistent/axes-measure" });
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ step: "S6", id: "axes", status: "SKIPPED" });
    // "no measurer" in the private tree; the public tree has no golden set, so
    // the gap it meets first is the missing documents. Either way: a reason.
    expect(rows[0].reason).toMatch(/no measurer|no documents/);
  });
});

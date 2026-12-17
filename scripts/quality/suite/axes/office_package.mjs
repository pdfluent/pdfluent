// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// office_package.mjs — is an exported .docx / .xlsx / .pptx still a package an
// Office application can open, and how much of the document's text is in it?
//
// This is the "zip+XML validation" QUALITY_ROUNDS.md asked for, done without a
// dependency: Node reads the zip itself (zlib for deflate, its own CRC-32) and
// checks every XML part for well-formedness with a small tokenizer. It is not a
// schema validator and does not claim to be: a package can pass here and still
// be refused by Word. What it does catch is the failure that matters most and
// costs least to see -- a truncated archive, a part that is not XML, a content
// type or relationship that points at a part that is not there, a package
// without the part its format requires. `soffice` opening the file is the
// stronger test and stays a release-host step (docs/QUALITY_ROUNDS.md).
//
//   node office_package.mjs <file> <docx|xlsx|pptx>   prints the check as JSON;
//                                                     exit 1 when it is not valid

import { readFileSync } from "node:fs";
import { inflateRawSync } from "node:zlib";
import { isMainModule } from "../../../lib/main-module.mjs";

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

/** CRC-32 (IEEE), as zip stores it. */
export function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/**
 * Every entry of a zip archive, decompressed and CRC-checked.
 * Returns `{ entries: Map<name, Buffer>, problems: string[] }`; a problem with
 * the archive as a whole leaves `entries` empty.
 */
export function readZip(buf) {
  const problems = [];
  const entries = new Map();
  const min = Math.max(0, buf.length - 0xffff - 22);
  let eocd = -1;
  for (let i = buf.length - 22; i >= min; i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) return { entries, problems: ["not a zip archive: no end-of-central-directory record"] };
  const count = buf.readUInt16LE(eocd + 10);
  const cdSize = buf.readUInt32LE(eocd + 12);
  const cdOffset = buf.readUInt32LE(eocd + 16);
  if (cdOffset === 0xffffffff || count === 0xffff) {
    return { entries, problems: ["ZIP64 archive: this checker reads only classic zip, so the package was not checked"] };
  }
  if (cdOffset + cdSize > eocd) return { entries, problems: ["the central directory runs past its end record (truncated archive)"] };
  let p = cdOffset;
  for (let n = 0; n < count; n++) {
    if (p + 46 > buf.length || buf.readUInt32LE(p) !== 0x02014b50) {
      problems.push(`central directory entry ${n} is missing or damaged`);
      break;
    }
    const method = buf.readUInt16LE(p + 10);
    const crc = buf.readUInt32LE(p + 16);
    const csize = buf.readUInt32LE(p + 20);
    const usize = buf.readUInt32LE(p + 24);
    const nameLen = buf.readUInt16LE(p + 28);
    const extraLen = buf.readUInt16LE(p + 30);
    const commentLen = buf.readUInt16LE(p + 32);
    const local = buf.readUInt32LE(p + 42);
    const name = buf.subarray(p + 46, p + 46 + nameLen).toString("utf8");
    p += 46 + nameLen + extraLen + commentLen;
    if (entries.has(name)) { problems.push(`${name} appears twice in the archive`); continue; }
    if (local + 30 > buf.length || buf.readUInt32LE(local) !== 0x04034b50) {
      problems.push(`${name}: local header missing`);
      continue;
    }
    const start = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
    if (start + csize > buf.length) { problems.push(`${name}: data runs past the end of the archive`); continue; }
    const raw = buf.subarray(start, start + csize);
    let data;
    try {
      if (method === 0) data = Buffer.from(raw);
      else if (method === 8) data = inflateRawSync(raw);
      else { problems.push(`${name}: compression method ${method} is not one Office writes`); continue; }
    } catch (e) {
      problems.push(`${name}: does not inflate (${String(e.message).split("\n")[0]})`);
      continue;
    }
    if (data.length !== usize) problems.push(`${name}: ${data.length} bytes, the directory says ${usize}`);
    else if (crc32(data) !== crc) problems.push(`${name}: CRC mismatch`);
    entries.set(name, data);
  }
  return { entries, problems };
}

const ENTITY = /&(?:[A-Za-z_][\w.-]*|#[0-9]+|#x[0-9A-Fa-f]+);/y;

/**
 * Well-formedness, approximately: one root, every tag closed in order, no
 * stray `<` or `&`, attribute values quoted. Returns the first problem or "".
 */
export function xmlProblem(text) {
  let s = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const stack = [];
  let roots = 0;
  let i = 0;
  const n = s.length;
  while (i < n) {
    const lt = s.indexOf("<", i);
    const chunk = lt < 0 ? s.slice(i) : s.slice(i, lt);
    // Character data: every & starts an entity.
    for (let a = chunk.indexOf("&"); a >= 0; a = chunk.indexOf("&", a + 1)) {
      ENTITY.lastIndex = a;
      if (!ENTITY.test(chunk)) return `bad entity reference near "${chunk.slice(a, a + 12)}"`;
    }
    if (!stack.length && chunk.trim()) return "text outside the root element";
    if (lt < 0) break;
    if (s.startsWith("<?", lt)) {
      const e = s.indexOf("?>", lt + 2);
      if (e < 0) return "unterminated processing instruction";
      i = e + 2; continue;
    }
    if (s.startsWith("<!--", lt)) {
      const e = s.indexOf("-->", lt + 4);
      if (e < 0) return "unterminated comment";
      i = e + 3; continue;
    }
    if (s.startsWith("<![CDATA[", lt)) {
      if (!stack.length) return "CDATA outside the root element";
      const e = s.indexOf("]]>", lt + 9);
      if (e < 0) return "unterminated CDATA section";
      i = e + 3; continue;
    }
    if (s.startsWith("<!DOCTYPE", lt)) return "a DOCTYPE in an Office part";
    // A tag. Find its end outside quoted attribute values.
    let j = lt + 1;
    let quote = "";
    for (; j < n; j++) {
      const c = s[j];
      if (quote) { if (c === quote) quote = ""; else if (c === "<") return "< inside an attribute value"; }
      else if (c === '"' || c === "'") quote = c;
      else if (c === ">") break;
      else if (c === "<") return "a tag that does not close before the next one opens";
    }
    if (j >= n) return "unterminated tag at the end of the part";
    const body = s.slice(lt + 1, j);
    i = j + 1;
    if (body.startsWith("/")) {
      const name = body.slice(1).trim();
      const open = stack.pop();
      if (open !== name) return `</${name}> closes <${open ?? "nothing"}>`;
      continue;
    }
    const selfClosing = body.endsWith("/");
    const inner = selfClosing ? body.slice(0, -1) : body;
    const m = /^([A-Za-z_][\w.:-]*)/.exec(inner);
    if (!m) return `a tag with no name: <${body.slice(0, 20)}>`;
    const attrs = inner.slice(m[1].length);
    const attrRe = /\s+([A-Za-z_][\w.:-]*)\s*=\s*("[^"]*"|'[^']*')/y;
    let k = 0;
    const seen = new Set();
    while (k < attrs.length) {
      attrRe.lastIndex = k;
      const a = attrRe.exec(attrs);
      if (!a) {
        if (attrs.slice(k).trim() === "") break;
        return `<${m[1]}> has an attribute that is not name="value"`;
      }
      if (seen.has(a[1])) return `<${m[1]}> repeats attribute ${a[1]}`;
      seen.add(a[1]);
      const v = a[2].slice(1, -1);
      for (let q = v.indexOf("&"); q >= 0; q = v.indexOf("&", q + 1)) {
        ENTITY.lastIndex = q;
        if (!ENTITY.test(v)) return `bad entity reference in ${m[1]}/@${a[1]}`;
      }
      k = attrRe.lastIndex;
    }
    if (!stack.length) {
      roots++;
      if (roots > 1) return "more than one root element";
    }
    if (!selfClosing) stack.push(m[1]);
  }
  if (stack.length) return `<${stack[stack.length - 1]}> is never closed`;
  if (!roots) return "no root element";
  return "";
}

const decode = (t) => t
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&apos;/g, "'")
  .replace(/&#x([0-9a-fA-F]+);/g, (_, h) => String.fromCodePoint(Number.parseInt(h, 16)))
  .replace(/&#([0-9]+);/g, (_, d) => String.fromCodePoint(Number.parseInt(d, 10)))
  .replace(/&amp;/g, "&");

/** Text of a WordprocessingML or DrawingML part: runs joined within a paragraph. */
function paragraphText(xml, para, run) {
  const out = [];
  for (const p of xml.split(new RegExp(`</${para}>`))) {
    const pieces = [];
    const re = new RegExp(`<${run}(?:\\s[^>]*)?>([^<]*)</${run}>|<(?:w:tab|w:br|a:br)\\b[^>]*/>`, "g");
    for (const m of p.matchAll(re)) pieces.push(m[1] === undefined ? " " : decode(m[1]));
    out.push(pieces.join(""));
  }
  return out.join(" ");
}

function cellTexts(entries) {
  const texts = [];
  const shared = [];
  const sst = entries.get("xl/sharedStrings.xml");
  if (sst) {
    for (const si of sst.toString("utf8").split("</si>").slice(0, -1)) {
      shared.push([...si.matchAll(/<t(?:\s[^>]*)?>([^<]*)<\/t>/g)].map((m) => decode(m[1])).join(""));
    }
  }
  for (const [name, data] of entries) {
    if (!/^xl\/worksheets\/[^/]+\.xml$/.test(name)) continue;
    for (const c of data.toString("utf8").matchAll(/<c\b([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)/g)) {
      const type = /\bt="([^"]*)"/.exec(c[1])?.[1] ?? "n";
      const body = c[2] ?? "";
      if (type === "s") {
        const idx = /<v>([^<]*)<\/v>/.exec(body)?.[1];
        if (idx !== undefined && shared[Number(idx)] !== undefined) texts.push(shared[Number(idx)]);
      } else if (type === "inlineStr") {
        texts.push([...body.matchAll(/<t(?:\s[^>]*)?>([^<]*)<\/t>/g)].map((m) => decode(m[1])).join(""));
      } else {
        const v = /<v>([^<]*)<\/v>/.exec(body)?.[1];
        if (v !== undefined) texts.push(decode(v));
      }
    }
  }
  return texts.join(" ");
}

const REQUIRED = {
  docx: { parts: ["word/document.xml"], some: [] },
  xlsx: { parts: ["xl/workbook.xml"], some: [[/^xl\/worksheets\/[^/]+\.xml$/, "a worksheet"]] },
  pptx: { parts: ["ppt/presentation.xml"], some: [[/^ppt\/slides\/slide\d+\.xml$/, "a slide"]] },
};

/** Resolve a relationship target against the part its .rels file describes. */
function resolveTarget(relsName, target) {
  if (target.startsWith("/")) return target.slice(1);
  // word/_rels/document.xml.rels describes word/document.xml; _rels/.rels
  // describes the package root.
  const owner = relsName.replace(/(^|\/)_rels\/([^/]*)\.rels$/, "$1$2");
  const parts = owner.split("/").slice(0, -1);
  for (const seg of target.split("/")) {
    if (seg === "..") parts.pop();
    else if (seg !== "." && seg !== "") parts.push(seg);
  }
  return parts.join("/");
}

/**
 * Check one exported package.
 *   format: "docx" | "xlsx" | "pptx"
 * Returns { valid, problems, words, parts }.
 */
export function checkPackage(buf, format) {
  const req = REQUIRED[format];
  if (!req) throw new Error(`unknown Office format ${format}`);
  const { entries, problems } = readZip(buf);
  if (!entries.size) {
    if (!problems.length) problems.push("the archive holds no parts");
    return { valid: false, problems, words: 0, parts: 0 };
  }
  for (const p of ["[Content_Types].xml", "_rels/.rels", ...req.parts]) {
    if (!entries.has(p)) problems.push(`${p} is missing`);
  }
  for (const [re, what] of req.some) {
    if (![...entries.keys()].some((k) => re.test(k))) problems.push(`the package holds no ${what}`);
  }
  for (const [name, data] of entries) {
    if (!/\.(xml|rels)$/.test(name)) continue;
    const problem = xmlProblem(data.toString("utf8"));
    if (problem) problems.push(`${name} is not well-formed XML: ${problem}`);
  }
  const ct = entries.get("[Content_Types].xml")?.toString("utf8") ?? "";
  for (const m of ct.matchAll(/<Override\b[^>]*\bPartName="([^"]+)"/g)) {
    const part = decode(m[1]).replace(/^\//, "");
    if (!entries.has(part)) problems.push(`[Content_Types].xml names ${part}, which is not in the package`);
  }
  for (const [name, data] of entries) {
    if (!name.endsWith(".rels")) continue;
    for (const m of data.toString("utf8").matchAll(/<Relationship\b([^>]*)\/?>/g)) {
      if (/\bTargetMode="External"/.test(m[1])) continue;
      const target = /\bTarget="([^"]+)"/.exec(m[1])?.[1];
      if (!target) continue;
      const resolved = resolveTarget(name, decode(target));
      if (!entries.has(resolved)) problems.push(`${name} points at ${resolved}, which is not in the package`);
    }
  }
  let text = "";
  if (format === "docx") text = paragraphText(entries.get("word/document.xml")?.toString("utf8") ?? "", "w:p", "w:t");
  else if (format === "pptx") {
    text = [...entries.keys()].filter((k) => /^ppt\/slides\/slide\d+\.xml$/.test(k)).sort()
      .map((k) => paragraphText(entries.get(k).toString("utf8"), "a:p", "a:t")).join(" ");
  } else text = cellTexts(entries);
  return { valid: problems.length === 0, problems, words: countWords(text), parts: entries.size };
}

/** Whitespace-separated words, the same rule the measurer applies to the PDF. */
export function countWords(text) {
  return String(text).split(/\s+/).filter(Boolean).length;
}

// Run directly, not imported (scripts/lib/main-module.mjs). For a person looking
// at one exported file; S6 imports checkPackage through assemble.mjs.
function cli() {
  const [file, format] = process.argv.slice(2);
  if (!file || !format) { console.error("usage: office_package.mjs <file> <docx|xlsx|pptx>"); return 2; }
  const result = checkPackage(readFileSync(file), format);
  console.log(JSON.stringify(result, null, 2));
  return result.valid ? 0 : 1;
}

if (isMainModule(import.meta.url)) process.exitCode = cli();

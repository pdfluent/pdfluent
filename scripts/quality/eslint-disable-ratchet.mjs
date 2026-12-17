// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

/**
 * The `eslint-disable` directives in src/ may only become fewer (#1706).
 *
 * `npm run lint` passes as long as every warning it would give is switched off
 * in place, so a lint that is green says nothing about how many rules are
 * being stepped around. When this guard landed there were 73 directives in
 * src/: 69 `react-hooks/exhaustive-deps`, 2 `@typescript-eslint/no-explicit-any`,
 * 1 `react-hooks/rules-of-hooks` and 1 `no-constant-condition`.
 *
 * The count per rule is recorded in BASELINE_PATH, a ceiling that only goes
 * down. The check fails when a rule has more directives than its ceiling (a
 * new one, or one moved from another rule), and when it has fewer: whoever
 * removes a directive lowers the ceiling in the same change, so the number in
 * the baseline is always the number in the tree.
 *
 * What counts: each rule named by an `eslint-disable`, `eslint-disable-line`
 * or `eslint-disable-next-line` comment in src/**.{ts,tsx,js,jsx,mjs,cjs}. A
 * directive without a rule disables everything and counts as `*`. Text that
 * only looks like a directive inside a string literal is not a directive.
 *
 * Usage: node scripts/quality/eslint-disable-ratchet.mjs [--check | --baseline]
 *   --check     (default) exit 1 when the tree and the baseline disagree
 *   --baseline  write the current counts; only for lowering, review the diff
 */

import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve as resolvePath, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isMainModule } from '../lib/main-module.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
export const REPO = resolvePath(HERE, '..', '..');
export const BASELINE_PATH = 'scripts/quality/eslint-disable.baseline.json';
const SOURCE_EXT = /\.(ts|tsx|js|jsx|mjs|cjs)$/;

/** The recorded ceilings: `{ total, rules: { [rule]: n } }`. */
export function readBaseline(root = REPO) {
  const parsed = JSON.parse(readFileSync(join(root, BASELINE_PATH), 'utf8'));
  return { total: parsed.total, rules: parsed.rules ?? {} };
}

/** The text of every comment in a JS/TS source, strings and templates skipped. */
export function comments(source) {
  const out = [];
  let i = 0;
  const n = source.length;
  while (i < n) {
    const c = source[i];
    const next = source[i + 1];
    if (c === '/' && next === '/') {
      const end = source.indexOf('\n', i);
      const stop = end === -1 ? n : end;
      out.push(source.slice(i + 2, stop));
      i = stop;
    } else if (c === '/' && next === '*') {
      const end = source.indexOf('*/', i + 2);
      const stop = end === -1 ? n : end;
      out.push(source.slice(i + 2, stop));
      i = stop + 2;
    } else if (c === '"' || c === "'" || c === '`') {
      i += 1;
      while (i < n && source[i] !== c) {
        if (source[i] === '\\') i += 1;
        else if (c !== '`' && source[i] === '\n') break;
        i += 1;
      }
      i += 1;
    } else {
      i += 1;
    }
  }
  return out;
}

const DIRECTIVE = /^\s*eslint-disable(?:-next-line|-line)?(?=\s|$)([\s\S]*)$/;

/** The rule named by each disable directive in a source, in order; `*` for all rules. */
export function directivesIn(source) {
  const rules = [];
  for (const comment of comments(source)) {
    const match = DIRECTIVE.exec(comment);
    if (!match) continue;
    const list = match[1].split(/\s--\s|\s--$/)[0].trim();
    if (list === '') {
      rules.push('*');
      continue;
    }
    for (const rule of list.split(',')) {
      const name = rule.trim();
      if (name !== '') rules.push(name);
    }
  }
  return rules;
}

function walk(dir, out) {
  let entries;
  try {
    entries = readdirSync(dir);
  } catch {
    return out;
  }
  for (const name of entries) {
    if (name === 'node_modules') continue;
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, out);
    else if (SOURCE_EXT.test(name)) out.push(path);
  }
  return out;
}

/** The source files under src/, repo-relative with '/' separators. */
export function sources(root = REPO) {
  return walk(join(root, 'src'), [])
    .map((path) => path.slice(root.length + 1).split(sep).join('/'))
    .sort();
}

/** The directives in src/ now: `{ total, rules }`, rules sorted by count then name. */
export function count(root = REPO) {
  const tally = new Map();
  for (const file of sources(root)) {
    for (const rule of directivesIn(readFileSync(join(root, file), 'utf8'))) {
      tally.set(rule, (tally.get(rule) ?? 0) + 1);
    }
  }
  const rules = Object.fromEntries(
    [...tally.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])),
  );
  const total = Object.values(rules).reduce((sum, n) => sum + n, 0);
  return { total, rules };
}

/** Every way the tree and the baseline disagree; empty when they agree. */
export function check(root = REPO, baseline = readBaseline(root)) {
  const problems = [];
  const now = count(root);
  const ceilings = baseline.rules ?? {};
  const recordedSum = Object.values(ceilings).reduce((sum, n) => sum + n, 0);
  if (baseline.total !== recordedSum) {
    problems.push(
      `${BASELINE_PATH}: total ${baseline.total} is not the sum of its rules (${recordedSum})`,
    );
  }
  const names = new Set([...Object.keys(ceilings), ...Object.keys(now.rules)]);
  for (const rule of [...names].sort()) {
    const have = now.rules[rule] ?? 0;
    const allowed = ceilings[rule] ?? 0;
    if (have > allowed) {
      problems.push(
        `${rule}: ${have} > baseline ${allowed}. A new eslint-disable in src/: fix the code instead, ` +
          `or raise ${BASELINE_PATH} in the same change and say why.`,
      );
    } else if (have < allowed) {
      problems.push(
        `${rule}: ${have} < baseline ${allowed}. Good: lower the baseline with ` +
          '`node scripts/quality/eslint-disable-ratchet.mjs --baseline` and commit it.',
      );
    }
  }
  return problems;
}

/** Record the current counts as the baseline. */
export function writeBaseline(root = REPO) {
  const now = count(root);
  const body = {
    reason:
      'Most eslint-disable directives src/ may hold, per rule (#1706). A ceiling only goes down: see scripts/quality/eslint-disable-ratchet.mjs.',
    total: now.total,
    rules: now.rules,
  };
  writeFileSync(join(root, BASELINE_PATH), `${JSON.stringify(body, null, 2)}\n`);
  return now;
}

function main(argv) {
  if (argv.includes('--baseline')) {
    const now = writeBaseline();
    process.stdout.write(`eslint-disable ratchet: baseline written, ${now.total} directive(s)\n`);
    return 0;
  }
  const problems = check();
  if (problems.length > 0) {
    process.stderr.write(`eslint-disable ratchet (#1706): ${problems.length} problem(s)\n`);
    for (const problem of problems) process.stderr.write(`  ${problem}\n`);
    return 1;
  }
  process.stdout.write(`eslint-disable ratchet: ${count().total} directive(s), at the baseline\n`);
  return 0;
}

if (isMainModule(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

/**
 * #1706: the number of `eslint-disable` directives in src/ only goes down.
 *
 * Red when: a directive is added to src/ without the baseline in
 * scripts/quality/eslint-disable.baseline.json being raised in the same
 * change (which review then sees), a directive is moved from one rule to
 * another, or one is removed and the baseline is left above the real count.
 */

import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  check,
  count,
  directivesIn,
  readBaseline,
  // eslint-disable-next-line @typescript-eslint/ban-ts-comment
  // @ts-ignore -- plain ESM tool script, deliberately not part of the app build
} from '../scripts/quality/eslint-disable-ratchet.mjs';

interface Counts { total: number; rules: Record<string, number> }

function fixture(files: Record<string, string>, baseline: Counts): string {
  const root = mkdtempSync(join(tmpdir(), 'eslint-disable-ratchet-'));
  mkdirSync(join(root, 'src'), { recursive: true });
  mkdirSync(join(root, 'scripts', 'quality'), { recursive: true });
  for (const [path, body] of Object.entries(files)) {
    mkdirSync(join(root, path, '..'), { recursive: true });
    writeFileSync(join(root, path), body);
  }
  writeFileSync(
    join(root, 'scripts', 'quality', 'eslint-disable.baseline.json'),
    JSON.stringify(baseline),
  );
  return root;
}

const ONE_DEPS = 'useEffect(() => {}, []); // eslint-disable-line react-hooks/exhaustive-deps\n';

describe('eslint-disable ratchet (#1706)', () => {
  it('the tree is at its baseline', () => {
    expect(check()).toEqual([]);
  });

  it('the baseline is the 73 directives #1706 counted', () => {
    const baseline = readBaseline() as Counts;
    expect(baseline.total).toBe(73);
    expect(baseline.rules).toEqual({
      'react-hooks/exhaustive-deps': 69,
      '@typescript-eslint/no-explicit-any': 2,
      'react-hooks/rules-of-hooks': 1,
      'no-constant-condition': 1,
    });
    expect(count()).toEqual(baseline);
  });

  it('reads every directive form, one entry per rule', () => {
    const src = [
      '// eslint-disable-next-line react-hooks/exhaustive-deps',
      'x(); // eslint-disable-line no-console, no-debugger',
      '/* eslint-disable @typescript-eslint/no-explicit-any */',
      '/* eslint-enable @typescript-eslint/no-explicit-any */',
      '/* eslint-disable */',
      "const s = 'eslint-disable-line in a string is not a directive';",
    ].join('\n');
    expect(directivesIn(src)).toEqual([
      'react-hooks/exhaustive-deps',
      'no-console',
      'no-debugger',
      '@typescript-eslint/no-explicit-any',
      '*',
    ]);
  });

  it('fails when a directive is added without changing the baseline', () => {
    const root = fixture(
      { 'src/a.tsx': ONE_DEPS + ONE_DEPS },
      { total: 1, rules: { 'react-hooks/exhaustive-deps': 1 } },
    );
    const problems = check(root);
    expect(problems.join('\n')).toMatch(/react-hooks\/exhaustive-deps: 2 > baseline 1/);
  });

  it('fails when a directive is moved to another rule at the same total', () => {
    const root = fixture(
      { 'src/a.ts': '// eslint-disable-next-line no-console\nconsole.log(1);\n' },
      { total: 1, rules: { 'react-hooks/exhaustive-deps': 1 } },
    );
    expect(check(root).join('\n')).toMatch(/no-console: 1 > baseline 0/);
  });

  it('fails when one is removed and the baseline is not lowered', () => {
    const root = fixture({ 'src/a.tsx': ONE_DEPS }, { total: 2, rules: { 'react-hooks/exhaustive-deps': 2 } });
    expect(check(root).join('\n')).toMatch(/lower the baseline/);
  });

  it('passes at the baseline, and ignores files outside src/ and non-source files', () => {
    const root = fixture(
      {
        'src/a.tsx': ONE_DEPS,
        'src/notes.md': ONE_DEPS,
        'tests/b.test.ts': ONE_DEPS,
      },
      { total: 1, rules: { 'react-hooks/exhaustive-deps': 1 } },
    );
    expect(check(root)).toEqual([]);
  });

  it('fails when the baseline total does not add up', () => {
    const root = fixture({ 'src/a.tsx': ONE_DEPS }, { total: 5, rules: { 'react-hooks/exhaustive-deps': 1 } });
    expect(check(root).join('\n')).toMatch(/total/);
  });
});

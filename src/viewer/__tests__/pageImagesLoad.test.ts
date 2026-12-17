// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Issue 1290: Undo after Add PDF removed the page the viewer was refreshing, and
// the failed background `list_page_images` call stayed on screen as an error
// toast. The refresh is not something the user asked for, so it must never toast.

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, expect, it, vi } from 'vitest';
import { fetchPageImages, type PageImageInfo } from '../pageImages';

const image: PageImageInfo = { index: 0, name: 'Im0', rect: [0, 0, 10, 10], pixelWidth: 1, pixelHeight: 1 };

describe('background page-image refresh (issue 1290)', () => {
  it('returns the images of a page that exists', async () => {
    const invoke = vi.fn().mockResolvedValue([image]);
    const log = vi.fn();
    await expect(fetchPageImages(1, () => 2, invoke, log)).resolves.toEqual([image]);
    expect(invoke).toHaveBeenCalledWith('list_page_images', { pageIndex: 1 });
    expect(log).not.toHaveBeenCalled();
  });

  it('does not ask for a page that Undo has removed', async () => {
    const invoke = vi.fn().mockRejectedValue(new Error('page index 3 out of range'));
    const log = vi.fn();
    await expect(fetchPageImages(3, () => 2, invoke, log)).resolves.toBeNull();
    expect(invoke).not.toHaveBeenCalled();
    expect(log).not.toHaveBeenCalled();
  });

  it('logs a failed refresh instead of throwing', async () => {
    const invoke = vi.fn().mockRejectedValue(new Error('page index 1 out of range'));
    const log = vi.fn();
    await expect(fetchPageImages(1, () => 2, invoke, log)).resolves.toBeNull();
    expect(log).toHaveBeenCalledWith(expect.stringContaining('list_page_images'));
  });

  it('is what the annotations hook uses, with no error toast', () => {
    const src = readFileSync(fileURLToPath(new URL('../hooks/useAnnotations.ts', import.meta.url)), 'utf8');
    expect(src).toContain('fetchPageImages(');
    expect(src).not.toMatch(/reportCommandFailure\(\s*'list_page_images'/);
  });
});

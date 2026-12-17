// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Issue 4296: a text selection disappeared when the user scrolled. The scroll
// tracker moves the current page, the selected page lost its text layer (and
// pages past the render window unmount), and the native selection collapsed
// with the nodes it pointed into. Selection is a browser thing jsdom does not
// model, so this runs in a browser against the real TextLayer and the real
// selection wiring (tests/e2e/harness/text-selection.*).

import { test, expect, type Page } from './helpers/guarded-test';

async function openHarness(page: Page): Promise<void> {
  await page.goto('/tests/e2e/harness/text-selection.html');
  await page.locator('[data-page-index="0"] [data-testid="text-span"]').first().waitFor({ state: 'visible', timeout: 15_000 });
}

/** Scroll the canvas so `pageIdx` is in the middle and wait for the tracker. */
async function scrollToPage(page: Page, pageIdx: number, offset = 0): Promise<void> {
  await page.locator('.canvas').evaluate((el, [i, off]) => {
    const p = el.querySelector<HTMLElement>(`[data-page-index="${i}"]`)!;
    el.scrollTop = p.offsetTop + off;
  }, [pageIdx, offset] as const);
  await expect.poll(() => page.evaluate(() => (window as unknown as { __current: number }).__current)).toBe(pageIdx);
  // Let React commit and any restore run.
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function drag(page: Page, from: string, to: string): Promise<void> {
  const a = (await page.locator(from).boundingBox())!;
  const b = (await page.locator(to).boundingBox())!;
  await page.mouse.move(a.x + 2, a.y + a.height / 2);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 8 });
  await page.mouse.move(b.x + b.width - 2, b.y + b.height / 2, { steps: 2 });
  await page.mouse.up();
}

const selected = (page: Page) => page.evaluate(() => window.getSelection()?.toString() ?? '');

/** What a copy puts on the clipboard: the handler's data, else the native selection. */
const copied = (page: Page) => page.evaluate(() => {
  let out = '';
  const grab = (e: ClipboardEvent) => {
    out = e.defaultPrevented ? (e.clipboardData?.getData('text/plain') ?? '') : (window.getSelection()?.toString() ?? '');
  };
  window.addEventListener('copy', grab);
  document.execCommand('copy');
  window.removeEventListener('copy', grab);
  return out;
});

const span = (p: number, s: number) => `[data-page-index="${p}"] [data-testid="text-span"] >> nth=${s}`;

test('selection on page 1 survives scrolling to page 5 and back', async ({ page }) => {
  await openHarness(page);
  await drag(page, span(0, 2), span(0, 4));
  const before = await selected(page);
  expect(before).toContain('Page 1 line 3');
  expect(before).toContain('Page 1 line 5');

  await scrollToPage(page, 4);
  await scrollToPage(page, 0);

  expect(await selected(page)).toBe(before);
  expect(await copied(page)).toBe(before);
});

test('copy while the selected page is scrolled out of view returns the selected text', async ({ page }) => {
  await openHarness(page);
  await drag(page, span(0, 2), span(0, 4));
  const before = await selected(page);
  await scrollToPage(page, 4);
  expect(await copied(page)).toBe(before);
});

test('cross-page selection survives scrolling', async ({ page }) => {
  await openHarness(page);
  // Page 2 was never the current page: it has text only because every page in
  // the render window gets its own spans.
  await scrollToPage(page, 0, 300);
  await drag(page, span(0, 18), span(1, 1));
  const before = await selected(page);
  expect(before).toContain('Page 1 line 19');
  expect(before).toContain('Page 2 line 2');

  await scrollToPage(page, 5);
  await scrollToPage(page, 0, 300);

  expect(await selected(page)).toBe(before);
  expect(await copied(page)).toBe(before);
});

test('a click clears the selection, also after scrolling', async ({ page }) => {
  await openHarness(page);
  await drag(page, span(0, 2), span(0, 4));
  expect(await selected(page)).not.toBe('');
  await scrollToPage(page, 4);
  await page.locator(span(4, 6)).click();
  await scrollToPage(page, 0);
  expect(await selected(page)).toBe('');
});

// S10 (#4295/#4296 polish). Select All marks the whole document, but only the
// pages in the render window have text: the highlight was the DOM selection's,
// so a page that mounted afterwards was not highlighted, and once an end of
// the range unmounted the browser dropped the highlight everywhere.
const allSelected = (page: Page, p: number) =>
  page.locator(`[data-page-index="${p}"] [data-testid="text-layer"]`).getAttribute('data-all-selected');

test('after Select All every mounted page shows the selection, also one that mounts later', async ({ page }) => {
  await openHarness(page);
  await page.locator(span(1, 0)).waitFor({ state: 'visible' });
  await page.keyboard.press('ControlOrMeta+a');
  expect(await allSelected(page, 0)).toBe('true');
  expect(await allSelected(page, 1)).toBe('true');
  const fill = await page.locator(span(1, 3)).evaluate(el => getComputedStyle(el).backgroundColor);
  expect(fill).not.toBe('rgba(0, 0, 0, 0)');

  // Page 5 was not mounted at the time of the Select All.
  await scrollToPage(page, 5);
  await page.locator(span(5, 0)).waitFor({ state: 'visible' });
  expect(await allSelected(page, 5)).toBe('true');
  expect(await allSelected(page, 6)).toBe('true');
  await scrollToPage(page, 0);
  expect(await allSelected(page, 0)).toBe('true');

  // A click ends it on every page.
  await page.locator(span(0, 6)).click();
  expect(await allSelected(page, 0)).toBeNull();
  expect(await allSelected(page, 1)).toBeNull();
});

test('a selection on a page that is no longer current keeps its copy toolbar', async ({ page }) => {
  await openHarness(page);
  await drag(page, span(0, 2), span(0, 4));
  const before = await selected(page);
  const toolbar = page.locator('[data-page-index="0"] [data-testid="text-selection-toolbar"]');
  await expect(toolbar).toHaveAttribute('data-copy-text', before);

  // Page 0 stops being current, then leaves the render window and unmounts
  // with its toolbar; back on screen, the selection is put back, and so is
  // the toolbar.
  await scrollToPage(page, 1);
  await expect(toolbar).toHaveAttribute('data-copy-text', before);
  await scrollToPage(page, 4);
  await expect(toolbar).toHaveCount(0);
  await scrollToPage(page, 1);
  expect(await selected(page)).toBe(before);
  await expect(toolbar).toHaveAttribute('data-copy-text', before);
});

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// #4296: a text selection disappeared as soon as the page scrolled. The viewer
// held one span array for the current page only: a scroll that moved the
// current page emptied it, handed the page the selection lived on no spans
// (unmounting the nodes the selection was anchored to) and cleared the
// selection outright. The cache below keeps each mounted page's spans for as
// long as the page is in the render window and its revision is unchanged.

import { describe, it, expect } from 'vitest';
import type { TextSpan } from '../../../core/document';
import { EMPTY_PAGE_SPANS, pagesMissingSpans, storePageSpans, spansForPage, type PageSpanCache } from '../pageTextSpans';

function span(text: string): TextSpan {
  return { text, rect: { x: 0, y: 0, width: 10, height: 10 }, fontSize: 10 } as TextSpan;
}

describe('#4296 page text spans survive a scroll', () => {
  it('moving the current page keeps the spans of the page the selection is on', () => {
    const page2 = [span('selected words')];
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 2, revision: 0, spans: page2, currentPage: 2, radius: 2 });
    // The reader scrolls; page 3 becomes current and fetches its own spans.
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 3, revision: 0, spans: [span('next')], currentPage: 3, radius: 2 });
    // Same array: the text layer of page 2 keeps its nodes, so the selection does too.
    expect(spansForPage(cache, 'doc-a', 2, 0)).toBe(page2);
    expect(spansForPage(cache, 'doc-a', 3, 0)?.[0]?.text).toBe('next');
  });

  it('scrolling back to a page that is still cached needs no new extraction', () => {
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 0, revision: 0, spans: [span('a')], currentPage: 0, radius: 1 });
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 1, revision: 0, spans: [span('b')], currentPage: 1, radius: 1 });
    expect(spansForPage(cache, 'doc-a', 0, 0)).not.toBeNull();
  });

  it('a page that leaves the render window is dropped', () => {
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 0, revision: 0, spans: [span('a')], currentPage: 0, radius: 1 });
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 5, revision: 0, spans: [span('f')], currentPage: 5, radius: 1 });
    expect(spansForPage(cache, 'doc-a', 0, 0)).toBeNull();
  });

  it('an edit of the page (a new revision) makes its cached spans stale', () => {
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 1, revision: 0, spans: [span('old')], currentPage: 1, radius: 1 });
    expect(spansForPage(cache, 'doc-a', 1, 1)).toBeNull();
  });

  it('spans of another document are never shown, even for the same page and revision', () => {
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 0, revision: 0, spans: [span('a')], currentPage: 0, radius: 1 });
    expect(spansForPage(cache, 'doc-b', 0, 0)).toBeNull();
    cache = storePageSpans(cache, { documentId: 'doc-b', pageIndex: 1, revision: 0, spans: [span('b')], currentPage: 1, radius: 1 });
    expect(spansForPage(cache, 'doc-a', 0, 0)).toBeNull();
  });
});

describe('#4296 every mounted page gets its own spans', () => {
  const rev0 = () => 0;

  it('a fresh document asks for every page in the render window, current page first', () => {
    const missing = pagesMissingSpans(EMPTY_PAGE_SPANS, 'doc-a', 3, 2, 10, rev0);
    expect(missing.map(p => p.pageIndex)).toEqual([3, 4, 2, 5, 1]);
  });

  it('the window is clipped to the document', () => {
    expect(pagesMissingSpans(EMPTY_PAGE_SPANS, 'doc-a', 0, 2, 2, rev0).map(p => p.pageIndex)).toEqual([0, 1]);
  });

  it('a page that was never current but is on screen is asked for', () => {
    // Before the fix only the current page was extracted: page 1 below page 0
    // stayed without a text layer until it became current itself.
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: 0, revision: 0, spans: [span('a')], currentPage: 0, radius: 1 });
    expect(pagesMissingSpans(cache, 'doc-a', 0, 1, 5, rev0)).toEqual([{ pageIndex: 1, revision: 0 }]);
  });

  it('cached pages are not asked for again, an edited page is', () => {
    let cache: PageSpanCache = EMPTY_PAGE_SPANS;
    for (const i of [0, 1, 2]) {
      cache = storePageSpans(cache, { documentId: 'doc-a', pageIndex: i, revision: 0, spans: [span(String(i))], currentPage: 1, radius: 1 });
    }
    expect(pagesMissingSpans(cache, 'doc-a', 1, 1, 5, rev0)).toEqual([]);
    const revs = (i: number) => (i === 2 ? 1 : 0);
    expect(pagesMissingSpans(cache, 'doc-a', 1, 1, 5, revs)).toEqual([{ pageIndex: 2, revision: 1 }]);
  });

  it("another document's spans do not count", () => {
    const cache = storePageSpans(EMPTY_PAGE_SPANS, { documentId: 'doc-a', pageIndex: 0, revision: 0, spans: [span('a')], currentPage: 0, radius: 0 });
    expect(pagesMissingSpans(cache, 'doc-b', 0, 0, 1, rev0)).toEqual([{ pageIndex: 0, revision: 0 }]);
  });
});

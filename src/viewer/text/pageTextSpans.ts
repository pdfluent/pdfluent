// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Positioned text spans per mounted page (issue 4296). Each page in the render
// window keeps its own spans, so a scroll that moves the current page does not
// take the text layer -- and the selection anchored in it -- away from the
// page the reader selected on.

import type { TextSpan } from '../../core/document';

interface PageSpanEntry {
  documentId: string;
  revision: number;
  spans: TextSpan[];
}

/** Spans by page index. Immutable: every store returns a new map. */
export type PageSpanCache = ReadonlyMap<number, PageSpanEntry>;

export const EMPTY_PAGE_SPANS: PageSpanCache = new Map();

/** What one extraction produced, and where the viewer was when it landed. */
export interface StorePageSpans {
  /** The document the spans were read from; another document's are dropped. */
  documentId: string;
  pageIndex: number;
  /** `pageRevision` of the page the spans were read from. */
  revision: number;
  spans: TextSpan[];
  currentPage: number;
  /** Pages further than this from `currentPage` are not mounted; drop them. */
  radius: number;
}

/** Store a page's spans and drop the pages outside the render window. */
export function storePageSpans(cache: PageSpanCache, entry: StorePageSpans): PageSpanCache {
  const next = new Map<number, PageSpanEntry>();
  for (const [index, value] of cache) {
    if (value.documentId !== entry.documentId) continue;
    if (Math.abs(index - entry.currentPage) <= entry.radius) next.set(index, value);
  }
  next.set(entry.pageIndex, { documentId: entry.documentId, revision: entry.revision, spans: entry.spans });
  return next;
}

/** The page's spans, or `null` when it has none cached for this revision. */
export function spansForPage(
  cache: PageSpanCache,
  documentId: string | undefined,
  pageIndex: number,
  revision: number,
): TextSpan[] | null {
  const entry = cache.get(pageIndex);
  if (!entry || entry.documentId !== documentId || entry.revision !== revision) return null;
  return entry.spans;
}

/** A page whose spans have to be extracted, and the revision to extract them at. */
export interface MissingPageSpans {
  pageIndex: number;
  revision: number;
}

/**
 * Pages in the render window that have no spans cached for their current
 * revision, the current page first. Every mounted page needs its own spans:
 * a page that was never the current one otherwise has an empty text layer,
 * so a drag from the page above into it selects nothing there.
 */
export function pagesMissingSpans(
  cache: PageSpanCache,
  documentId: string,
  currentPage: number,
  radius: number,
  pageCount: number,
  revisionOf: (pageIndex: number) => number,
): MissingPageSpans[] {
  const order = [currentPage];
  for (let d = 1; d <= radius; d++) order.push(currentPage + d, currentPage - d);
  return order
    .filter(i => i >= 0 && i < pageCount)
    .map(i => ({ pageIndex: i, revision: revisionOf(i) }))
    .filter(p => spansForPage(cache, documentId, p.pageIndex, p.revision) === null);
}

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.


// A text selection in document coordinates (issue 4296).
//
// The browser's selection points at DOM text nodes. The page stack re-renders
// and unmounts text layers as the user scrolls, and a selection whose nodes go
// away collapses. Kept as (page, span, offset) it outlives the nodes and can
// be put back when they return. Text layers carry `data-text-page` and their
// spans `data-span-index` (TextLayer.tsx).

import type { TextSpan } from '../../core/document';

export interface TextPoint {
  page: number;
  span: number;
  /** Character offset inside the span's text. */
  offset: number;
}

export interface DocumentTextSelection {
  anchor: TextPoint;
  focus: TextPoint;
  /** The selected text as the browser serialised it when it was made. */
  text: string;
}

const SPAN_ATTR = 'data-span-index';
const PAGE_ATTR = 'data-text-page';

function spanPoint(page: number, spanEl: Element, atEnd: boolean): TextPoint {
  return {
    page,
    span: Number(spanEl.getAttribute(SPAN_ATTR)),
    offset: atEnd ? (spanEl.textContent?.length ?? 0) : 0,
  };
}

/** Map a DOM boundary point into a text layer to document coordinates. */
export function textPointFromDom(node: Node | null, offset: number): TextPoint | null {
  if (!node) return null;
  const el = node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement;
  const layer = el?.closest(`[${PAGE_ATTR}]`);
  if (!el || !layer) return null;
  const page = Number(layer.getAttribute(PAGE_ATTR));

  const spanEl = el.closest(`[${SPAN_ATTR}]`);
  if (spanEl && layer.contains(spanEl)) {
    if (node.nodeType === Node.TEXT_NODE) {
      return { page, span: Number(spanEl.getAttribute(SPAN_ATTR)), offset: Math.min(offset, (node as Text).length) };
    }
    return spanPoint(page, spanEl, offset > 0);
  }
  if (el === layer) {
    // Between spans: the offset is a child index.
    const child = layer.childNodes[offset];
    if (child instanceof Element && child.hasAttribute(SPAN_ATTR)) return spanPoint(page, child, false);
    const spans = layer.querySelectorAll(`:scope > [${SPAN_ATTR}]`);
    const last = spans[spans.length - 1];
    return last ? spanPoint(page, last, true) : null;
  }
  return null;
}

/** The document-coordinate form of a live selection, or null if an end lies outside the text layers. */
export function captureTextSelection(sel: Selection | null): DocumentTextSelection | null {
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
  const anchor = textPointFromDom(sel.anchorNode, sel.anchorOffset);
  const focus = textPointFromDom(sel.focusNode, sel.focusOffset);
  if (!anchor || !focus) return null;
  return { anchor, focus, text: sel.toString() };
}

function samePoint(a: TextPoint, b: TextPoint): boolean {
  return a.page === b.page && a.span === b.span && a.offset === b.offset;
}

export function sameTextSelection(a: DocumentTextSelection | null, b: DocumentTextSelection | null): boolean {
  if (!a || !b) return a === b;
  return samePoint(a.anchor, b.anchor) && samePoint(a.focus, b.focus);
}

/** Pages a selection covers, ends included. */
export function textSelectionPages(sel: DocumentTextSelection | null): number[] {
  if (!sel) return [];
  const lo = Math.min(sel.anchor.page, sel.focus.page);
  const hi = Math.max(sel.anchor.page, sel.focus.page);
  return Array.from({ length: hi - lo + 1 }, (_, i) => lo + i);
}

function domPoint(root: ParentNode, p: TextPoint): [Node, number] | null {
  const spanEl = root.querySelector(`[${PAGE_ATTR}="${p.page}"] [${SPAN_ATTR}="${p.span}"]`);
  if (!spanEl) return null;
  const text = spanEl.firstChild;
  if (text && text.nodeType === Node.TEXT_NODE) return [text, Math.min(p.offset, (text as Text).length)];
  return [spanEl, 0];
}

/** Whether both ends of the selection are mounted under `root`. */
export function textSelectionMounted(root: ParentNode, sel: DocumentTextSelection): boolean {
  return domPoint(root, sel.anchor) !== null && domPoint(root, sel.focus) !== null;
}

/** Put the selection back on the DOM. False when an end is not mounted. */
export function restoreTextSelection(root: ParentNode, sel: DocumentTextSelection, target: Selection): boolean {
  const a = domPoint(root, sel.anchor);
  const f = domPoint(root, sel.focus);
  if (!a || !f) return false;
  target.setBaseAndExtent(a[0], a[1], f[0], f[1]);
  return true;
}

/**
 * Spans a page's text layer shows. The current page shows its fresh spans;
 * other pages show the spans last extracted for them, so a selection that
 * starts or ends there keeps its text nodes while the current page moves.
 */
export function textSpansForPage(
  isCurrentPage: boolean,
  currentSpans: TextSpan[],
  cachedSpans: TextSpan[] | undefined,
): TextSpan[] {
  if (isCurrentPage) return currentSpans;
  return cachedSpans ?? NO_SPANS;
}

const NO_SPANS: TextSpan[] = [];

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Select All over the whole document (issues 4295 and 4296, slice S10).
//
// Cmd/Ctrl+A means every page, but only the pages in the render window have a
// text layer, so the DOM selection it draws covers those and nothing else. As
// soon as the user scrolled, the pages that mounted were not highlighted, and
// once an end of the range unmounted the browser dropped the highlight
// everywhere, although Cmd/Ctrl+C still copied the whole document.
//
// The "whole document is selected" state therefore lives here, outside the DOM.
// The keyboard shortcuts set and end it (useKeyboardShortcuts.ts); every text
// layer reads it and draws its spans as selected while it holds, whether it was
// mounted at the time of the Select All or after it (TextLayer.tsx).

import { useSyncExternalStore } from 'react';

let selected = false;
const listeners = new Set<() => void>();

function set(next: boolean): void {
  if (selected === next) return;
  selected = next;
  for (const l of Array.from(listeners)) l();
}

/** Whether the last Select All still holds. */
export function isWholeDocumentSelected(): boolean {
  return selected;
}

/** Called whenever the state changes; returns the unsubscribe function. */
export function subscribeWholeDocumentSelection(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/**
 * Select the whole document: set the state, and draw the DOM selection over
 * the text layers that are mounted, so the native copy and the browser's own
 * selection agree with it as far as they reach.
 */
export function selectWholeDocument(doc: Document | undefined = typeof document === 'undefined' ? undefined : document): void {
  set(true);
  if (!doc) return;
  const layers = doc.querySelectorAll('.pdf-text-layer');
  if (layers.length === 0) return;
  const allSpans = Array.from(layers).flatMap(l => Array.from(l.querySelectorAll('span')));
  if (allSpans.length === 0) return;
  const first = allSpans[0]?.firstChild;
  const last = allSpans[allSpans.length - 1]?.firstChild;
  if (!first || !last) return;
  const range = doc.createRange();
  range.setStart(first, 0);
  range.setEnd(last, last.textContent?.length ?? 0);
  const sel = doc.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
}

/** End the whole-document selection (a click, another key, a new document). */
export function endWholeDocumentSelection(): void {
  set(false);
}

/** The whole-document state as React state, for the text layers. */
export function useWholeDocumentSelected(): boolean {
  return useSyncExternalStore(subscribeWholeDocumentSelection, isWholeDocumentSelected, isWholeDocumentSelected);
}

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.


// Keeps the text selection across scrolling (issue 4296).
//
// The selection is held in document coordinates (documentTextSelection.ts).
// When the text layer it points into is re-rendered or unmounted — the scroll
// tracker moves the current page, the render window slides — the browser
// collapses it; once the spans are back it is put back. A copy while an end is
// scrolled away copies the text that was selected. Only a click in the pages,
// a new selection, or an explicit clear while the text is on screen ends it.

import { useEffect, useRef } from 'react';
import {
  captureTextSelection,
  restoreTextSelection,
  sameTextSelection,
  textSelectionMounted,
  type DocumentTextSelection,
} from '../text/documentTextSelection';

function touchesTextLayer(nodes: NodeList): boolean {
  for (const n of Array.from(nodes)) {
    if (!(n instanceof Element)) continue;
    if (n.matches('[data-text-page], [data-span-index]') || n.querySelector('[data-text-page], [data-span-index]')) return true;
  }
  return false;
}

function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target.isContentEditable;
}

/**
 * @param root        the page stack; the text layers live under it
 * @param documentKey identity of the open document; a new one drops the selection
 */
export function useDocumentTextSelection(root: HTMLElement | null, documentKey: unknown): void {
  const storedRef = useRef<DocumentTextSelection | null>(null);

  useEffect(() => {
    storedRef.current = null;
  }, [documentKey]);

  useEffect(() => {
    if (!root) return;
    const doc = root.ownerDocument;
    let pointerDown = false;
    // Set when text-layer nodes left the DOM since the selection was stored:
    // only then is a collapsed selection a casualty of rendering, not a choice.
    let lost = false;

    const within = (n: Node | null) => !!n && root.contains(n);

    const onSelectionChange = () => {
      const sel = doc.getSelection();
      const stored = storedRef.current;
      const captured = captureTextSelection(sel);
      if (captured) {
        storedRef.current = captured;
        lost = false;
        return;
      }
      if (!stored) return;
      if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {
        // Collapsed with its text still on screen: the user or the app cleared it.
        if (textSelectionMounted(root, stored)) storedRef.current = null;
        return;
      }
      // A selection elsewhere in the app replaces ours; one in the pages that
      // only lost an end to an unmounted page is ours, partly rendered.
      if (!within(sel.anchorNode) && !within(sel.focusNode)) storedRef.current = null;
    };

    const onMouseDown = (e: MouseEvent) => {
      if (e.button !== 0) return;
      pointerDown = true;
      const t = e.target as Element | null;
      // A click in the pages ends the selection (a drag starts a new one). The
      // selection toolbar acts on it and clears it itself.
      if (t && root.contains(t) && !t.closest('[data-testid="text-selection-toolbar"]')) {
        storedRef.current = null;
        lost = false;
      }
    };
    const onMouseUp = () => { pointerDown = false; };

    const observer = new MutationObserver(records => {
      const stored = storedRef.current;
      if (!stored) return;
      if (records.some(r => touchesTextLayer(r.removedNodes))) lost = true;
      if (!lost || pointerDown) return;
      if (!textSelectionMounted(root, stored)) return;
      const sel = doc.getSelection();
      if (!sel) return;
      if (!sameTextSelection(captureTextSelection(sel), stored)) restoreTextSelection(root, stored, sel);
      lost = false;
    });
    observer.observe(root, { childList: true, subtree: true });

    const onCopy = (e: ClipboardEvent) => {
      const stored = storedRef.current;
      if (!stored || !e.clipboardData || isEditable(e.target)) return;
      const sel = doc.getSelection();
      if (sameTextSelection(captureTextSelection(sel), stored)) return;
      const ours = !sel || sel.rangeCount === 0 || sel.isCollapsed || within(sel.anchorNode) || within(sel.focusNode);
      if (!ours) return;
      e.clipboardData.setData('text/plain', stored.text);
      e.preventDefault();
    };

    doc.addEventListener('selectionchange', onSelectionChange);
    doc.addEventListener('mousedown', onMouseDown, true);
    doc.addEventListener('mouseup', onMouseUp, true);
    doc.addEventListener('copy', onCopy);
    return () => {
      observer.disconnect();
      doc.removeEventListener('selectionchange', onSelectionChange);
      doc.removeEventListener('mousedown', onMouseDown, true);
      doc.removeEventListener('mouseup', onMouseUp, true);
      doc.removeEventListener('copy', onCopy);
    };
  }, [root]);
}

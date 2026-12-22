// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { useRef, useState, useLayoutEffect, useEffect, memo } from 'react';
import type { TextSpan } from '../../core/document';
import { getEditorFontFamily, toEditorTextSpan } from '../text/editorTextSpan';
import { runPlacement, turnedStyle, type PdfXywh } from '../geometry/pageSpace';
import { isWholeDocumentSelected, useWholeDocumentSelected } from '../text/wholeDocumentSelection';

// ---------------------------------------------------------------------------
// Props
// ---------------------------------------------------------------------------

interface SelectionPopupInfo {
  text: string;
  pdfRects: Array<{ x: number; y: number; width: number; height: number }>;
  anchorTop: number;
  anchorBottom: number;
  anchorLeft: number;
  anchorWidth: number;
}

interface TextLayerProps {
  textSpans: TextSpan[];
  pageWidthPt: number;
  pageHeightPt: number;
  zoom: number;
  /** Called when the user releases the mouse with a non-empty text selection.
   *  Rects are in text space (the spans' space: the rendered page, y up from
   *  its bottom); PageCanvas moves them to user space (S15). */
  onTextSelection?: (rects: Array<{ x: number; y: number; width: number; height: number }>) => void;
  /** Called when text is selected without an active annotation tool — shows floating toolbar. */
  onSelectionPopup?: (info: SelectionPopupInfo) => void;
  /**
   * When set, any span whose rect overlaps with this bounds (in PDF coordinate space)
   * will be hidden. Used to prevent ghost doubling while the inline editor overlays the paragraph.
   */
  editingParagraphBounds?: { x: number; y: number; width: number; height: number } | null;
  /** Index of the span currently spoken by TTS. That span gets a highlight background. -1 = none. */
  ttsHighlightSpanIndex?: number;
  /**
   * Only the text itself takes the pointer; the empty area between and around
   * the words lets clicks through to the markers (pictures, stamps) below.
   */
  passThrough?: boolean;
  /** Page this layer belongs to. Marks the layer so a selection can be kept
   *  in document coordinates (documentTextSelection.ts). */
  pageIndex?: number;
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/**
 * Returns true if two PDF-space rects intersect (with 2pt tolerance).
 */
function rectsOverlap(
  a: { x: number; y: number; width: number; height: number },
  b: { x: number; y: number; width: number; height: number },
  tolerance = 4,
): boolean {
  return (
    a.x < b.x + b.width + tolerance &&
    a.x + a.width > b.x - tolerance &&
    a.y < b.y + b.height + tolerance &&
    a.y + a.height > b.y - tolerance
  );
}

/**
 * The rectangles of a selection on the rendered page (client pixels, as
 * `Range.getClientRects` gives them) in text space: points from the rendered
 * page's bottom-left corner, y up, the space the spans are in
 * (src/viewer/geometry/pageSpace.ts). `origin` is the page's top-left corner
 * in client pixels and `pageHeightPt` the rendered page's height.
 */
export function clientRectsToPdf(
  rects: ReadonlyArray<{ left: number; top: number; width: number; height: number }>,
  origin: { left: number; top: number },
  pageHeightPt: number,
  zoom: number,
): PdfXywh[] {
  return rects
    .filter(r => r.width > 1 && r.height > 1)
    .map(r => {
      const relX = r.left - origin.left;
      const relY = r.top - origin.top;
      const w = r.width / zoom;
      const h = r.height / zoom;
      const x = relX / zoom;
      // PDF Y: bottom of the rect in PDF space (Y increases upward from page bottom)
      const y = pageHeightPt - (relY / zoom) - h;
      return { x, y, width: w, height: h };
    });
}

// ---------------------------------------------------------------------------
// Span Item Component (Supports scaleX scaling)
// ---------------------------------------------------------------------------

interface TextSpanItemProps {
  span: TextSpan;
  zoom: number;
  pageHeightPt: number;
  isHidden: boolean;
  fontFamily: string;
  idx: number;
  isTtsActive: boolean;
  /** Drawn as selected: the whole document is selected (Cmd/Ctrl+A, S10). */
  isSelected: boolean;
}

const TextSpanItem = memo(function TextSpanItem({
  span,
  zoom,
  pageHeightPt,
  isHidden,
  fontFamily,
  idx,
  isTtsActive,
  isSelected,
}: TextSpanItemProps) {
  const elementRef = useRef<HTMLSpanElement>(null);
  const [scaleX, setScaleX] = useState(1);

  // Laid out reading left to right at the run's own top-left corner and
  // turned about that corner the way the run reads, so on a turned page it
  // lies on the rendered glyphs (S15). Unturned: top = (pageHeightPt - y - h) * zoom.
  const placement = runPlacement(span.rect, span.turn ?? 0, pageHeightPt, zoom);
  const domWidth = placement.width;
  const domHeight = placement.height;

  useLayoutEffect(() => {
    const el = elementRef.current;
    if (!el || domWidth === undefined) return;

    const prevTransform = el.style.transform;
    el.style.transform = 'none';
    const measuredWidth = el.getBoundingClientRect().width;
    el.style.transform = prevTransform;

    if (measuredWidth > 0 && domWidth > 0) {
      setScaleX(domWidth / measuredWidth);
    }
  }, [span.text, domWidth, zoom]);

  return (
    <span
      ref={elementRef}
      key={idx}
      data-testid="text-span"
      data-span-index={idx}
      style={{
        position: 'absolute',
        ...turnedStyle(placement, scaleX !== 1 ? `scaleX(${scaleX})` : undefined),
        width: 'max-content',
        height: domHeight,
        fontSize: span.fontSize * zoom,
        fontFamily: fontFamily,
        lineHeight: 1.1,
        whiteSpace: 'pre',
        color: 'transparent',
        cursor: 'text',
        pointerEvents: 'auto',
        visibility: isHidden ? 'hidden' : 'visible',
        backgroundColor: isTtsActive ? 'rgba(255, 215, 0, 0.45)' : isSelected ? 'var(--selection-fill)' : undefined,
        borderRadius: isTtsActive ? '2px' : undefined,
        display: 'inline-block',
      }}
    >
      {span.text}
    </span>
  );
});

// ---------------------------------------------------------------------------
// Component
// ---------------------------------------------------------------------------

export const TextLayer = memo(function TextLayer({
  textSpans,
  pageWidthPt: _pageWidthPt,
  pageHeightPt,
  zoom,
  onTextSelection,
  onSelectionPopup,
  editingParagraphBounds,
  ttsHighlightSpanIndex = -1,
  passThrough = false,
  pageIndex,
}: TextLayerProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  // Cmd/Ctrl+A selects the whole document: every text layer draws its spans
  // as selected while that holds, also one that mounts after it (S10).
  const allSelected = useWholeDocumentSelected();

  /** The floating toolbar's data for the live selection, measured on this page. */
  function popupFor(sel: Selection): SelectionPopupInfo | null {
    if (sel.isCollapsed || sel.rangeCount === 0) return null;
    const range = sel.getRangeAt(0);
    const domRects = Array.from(range.getClientRects());
    const container = containerRef.current;
    if (domRects.length === 0 || !container) return null;
    const containerBounds = container.getBoundingClientRect();
    const pdfRects = clientRectsToPdf(domRects, containerBounds, pageHeightPt, zoom);
    if (pdfRects.length === 0) return null;
    // Compute anchor position relative to the container (DOM px)
    const firstRect = domRects[0]!;
    const lastRect = domRects[domRects.length - 1]!;
    const anchorTop = Math.min(firstRect.top, lastRect.top) - containerBounds.top;
    const anchorBottom = Math.max(firstRect.bottom, lastRect.bottom) - containerBounds.top;
    const anchorLeft = Math.min(...domRects.map(r => r.left)) - containerBounds.left;
    const anchorRight = Math.max(...domRects.map(r => r.right)) - containerBounds.left;
    return {
      text: sel.toString(),
      pdfRects,
      anchorTop,
      anchorBottom,
      anchorLeft,
      anchorWidth: anchorRight - anchorLeft,
    };
  }

  function handleMouseUp() {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
    const info = popupFor(sel);
    if (!info) return;

    const pdfRects = info.pdfRects;

    // Active annotation tool: create markup immediately and clear selection
    if (onTextSelection) {
      onTextSelection(pdfRects);
      sel.removeAllRanges();
      return;
    }

    // No active tool: show floating selection toolbar (don't clear selection)
    onSelectionPopup?.(info);
  }

  // A selection that ends on this page without a mouse-up here still gets
  // its toolbar (S10): one put back after the page's text layer remounted
  // (useDocumentTextSelection, issue 4296), so a selection on a page that is no
  // longer current keeps its toolbar, and one made with the keyboard. Not
  // for Select All, which means the whole document, not these spans.
  const popupForRef = useRef(popupFor);
  const onSelectionPopupRef = useRef(onSelectionPopup);
  useEffect(() => {
    popupForRef.current = popupFor;
    onSelectionPopupRef.current = onSelectionPopup;
  });
  const hasSpans = textSpans.length > 0;
  const offersPopup = onSelectionPopup !== undefined;
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !hasSpans || !offersPopup) return;
    const doc = container.ownerDocument;
    let pointerDown = false;
    const show = () => {
      if (pointerDown || isWholeDocumentSelected()) return;
      const sel = doc.getSelection();
      if (!sel || sel.isCollapsed || !sel.focusNode || !container.contains(sel.focusNode)) return;
      const info = popupForRef.current(sel);
      if (info) onSelectionPopupRef.current?.(info);
    };
    const onDown = () => { pointerDown = true; };
    const onUp = () => { pointerDown = false; };
    doc.addEventListener('mousedown', onDown, true);
    doc.addEventListener('mouseup', onUp, true);
    doc.addEventListener('selectionchange', show);
    show();
    return () => {
      doc.removeEventListener('mousedown', onDown, true);
      doc.removeEventListener('mouseup', onUp, true);
      doc.removeEventListener('selectionchange', show);
    };
  }, [hasSpans, offersPopup]);

  return (
    <div
      ref={containerRef}
      data-testid="text-layer"
      data-text-page={pageIndex}
      data-all-selected={allSelected ? 'true' : undefined}
      className="pdf-text-layer"
      style={{
        position: 'absolute',
        inset: 0,
        pointerEvents: passThrough ? 'none' : 'auto',
        userSelect: 'text',
        overflow: 'hidden',
      }}
      onMouseUp={handleMouseUp}
    >
      {textSpans.map((span, idx) => {
        const isHidden =
          editingParagraphBounds != null
            ? rectsOverlap(span.rect, editingParagraphBounds)
            : false;

        const editorSpan = toEditorTextSpan(span, 0, idx);
        const fontFamily = getEditorFontFamily(editorSpan);

        return (
          <TextSpanItem
            key={idx}
            span={span}
            zoom={zoom}
            pageHeightPt={pageHeightPt}
            isHidden={isHidden}
            fontFamily={fontFamily}
            idx={idx}
            isTtsActive={ttsHighlightSpanIndex === idx}
            isSelected={allSelected}
          />
        );
      })}
    </div>
  );
});

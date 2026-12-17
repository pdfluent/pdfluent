// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { useState, useRef, useEffect, memo, type PointerEvent as ReactPointerEvent } from 'react';
import {
  isMovableAnnotation,
  moveRect,
  resizeRect,
  type PdfRect,
  type ResizeHandle,
} from '../interaction/annotationGeometry';
import {
  pdfPointToViewPx,
  pdfXywhToView,
  spaceOr,
  uprightPageSpace,
  viewDeltaToPdf,
  type PageSpace,
} from '../geometry/pageSpace';

/** A drag in progress on the selected annotation: the whole box or one corner. */
interface DragState {
  id: string;
  grip: 'move' | ResizeHandle;
  startX: number;
  startY: number;
  origin: PdfRect;
  current: PdfRect;
}

const HANDLES: ResizeHandle[] = ['nw', 'ne', 'sw', 'se'];

/** Pointer travel below this is a click, not a move. */
const DRAG_THRESHOLD_PX = 3;

// ---------------------------------------------------------------------------
// Props
// ---------------------------------------------------------------------------

interface AnnotationMark {
  id: string;
  rect: { x: number; y: number; width: number; height: number };
  /** CSS color string from the PDF annotation (e.g. 'rgb(r,g,b)' or '#FFD700'). */
  color: string;
  /** PDF annotation type — drives type-specific visual rendering. */
  type?: string;
}

interface AnnotationOverlayProps {
  highlights: Array<{ x: number; y: number; width: number; height: number }>;
  pageWidthPt: number;
  pageHeightPt: number;
  /**
   * The page's visible box and rotation (S15). Without it the page is taken
   * as upright with its box at the origin, `pageWidthPt` x `pageHeightPt`.
   */
  pageSpace?: PageSpace;
  zoom: number;
  /** All annotations on this page — rendered as clickable markers behind the active highlight. */
  clickableAnnotations?: AnnotationMark[];
  /** Called when the user clicks an annotation marker. */
  onAnnotationClick?: (annotationId: string) => void;
  /** Search result rectangles for the current page — rendered as semi-transparent yellow highlights.
   *  In text space, like the spans they come from (S15); everything else here is user space. */
  searchHighlights?: Array<{ x: number; y: number; width: number; height: number }>;
  /** Index within searchHighlights that is the active result (orange highlight). */
  activeSearchHighlightIdx?: number;
  /** ID of the currently selected annotation — rendered with a distinct outline. */
  selectedAnnotationId?: string | null;
  /** Draft rectangle for the rectangle annotation tool — in PDF coords, shown as a preview outline. */
  draftRect?: { x: number; y: number; width: number; height: number } | null;
  /** Draft stroke for the freehand ink tool — PDF-space points, drawn as it is made. */
  draftInk?: Array<[number, number]> | null;
  /** Called when the user drags the selected annotation or one of its corners
   *  (J-46). The rect is in PDF space; without it the selection cannot move. */
  onAnnotationRectChange?: (annotationId: string, rect: PdfRect) => void;
}

// ---------------------------------------------------------------------------
// Component
// ---------------------------------------------------------------------------

export const AnnotationOverlay = memo(function AnnotationOverlay({
  highlights,
  pageWidthPt,
  pageHeightPt,
  pageSpace,
  zoom,
  clickableAnnotations = [],
  onAnnotationClick,
  searchHighlights = [],
  activeSearchHighlightIdx = -1,
  selectedAnnotationId = null,
  draftRect = null,
  draftInk = null,
  onAnnotationRectChange,
}: AnnotationOverlayProps) {
  const [hoveredMarkId, setHoveredMarkId] = useState<string | null>(null);
  const [drag, setDrag] = useState<DragState | null>(null);
  const dragRef = useRef<DragState | null>(null);
  // A drag ends in a click on the same mark; that click must not toggle the
  // selection off again.
  const suppressClickRef = useRef(false);
  const space = spaceOr(pageSpace, pageWidthPt, pageHeightPt);
  // The latest page space for the drag listeners, which outlive a render.
  const spaceRef = useRef(space);
  useEffect(() => { spaceRef.current = space; });
  /** A user-space rectangle to its SVG box on the rendered page. */
  const boxOf = (r: { x: number; y: number; width: number; height: number }) => pdfXywhToView(r, space, zoom);
  /** A text-space rectangle (search hits come from the text spans) to its SVG box. */
  const textBoxOf = (r: { x: number; y: number; width: number; height: number }) =>
    pdfXywhToView(r, uprightPageSpace(pageWidthPt, pageHeightPt), zoom);
  const at = (x: number, y: number) => pdfPointToViewPx(x, y, space, zoom);

  useEffect(() => {
    if (!drag) return;
    const onMove = (e: PointerEvent) => {
      const d = dragRef.current;
      if (!d) return;
      // On a turned page a drag to the right on screen is not +x in user space.
      const { dx, dy } = viewDeltaToPdf(e.clientX - d.startX, e.clientY - d.startY, spaceRef.current, zoom);
      const current = d.grip === 'move' ? moveRect(d.origin, dx, dy) : resizeRect(d.origin, d.grip, dx, dy);
      dragRef.current = { ...d, current };
      setDrag(dragRef.current);
    };
    const onUp = (e: PointerEvent) => {
      const d = dragRef.current;
      dragRef.current = null;
      setDrag(null);
      if (!d) return;
      const moved = Math.hypot(e.clientX - d.startX, e.clientY - d.startY) >= DRAG_THRESHOLD_PX;
      if (moved) {
        suppressClickRef.current = true;
        onAnnotationRectChange?.(d.id, d.current);
      }
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    return () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
  }, [drag !== null, zoom, onAnnotationRectChange]); // eslint-disable-line react-hooks/exhaustive-deps

  const startDrag = (e: ReactPointerEvent, id: string, grip: DragState['grip'], rect: PdfRect) => {
    if (!onAnnotationRectChange || e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    const d = { id, grip, startX: e.clientX, startY: e.clientY, origin: rect, current: rect };
    dragRef.current = d;
    setDrag(d);
  };

  const clickMark = (id: string) => {
    if (suppressClickRef.current) {
      suppressClickRef.current = false;
      return;
    }
    onAnnotationClick?.(id);
  };

  const selectedMark = clickableAnnotations.find(m => m.id === selectedAnnotationId);
  const editable = selectedMark !== undefined && isMovableAnnotation(selectedMark.type) && onAnnotationRectChange !== undefined;
  const frame = editable ? (drag?.id === selectedMark.id ? drag.current : selectedMark.rect) : null;

  return (
    <svg
      data-testid="annotation-overlay"
      style={{
        position: 'absolute',
        inset: 0,
        width: '100%',
        height: '100%',
        pointerEvents: 'none',
        overflow: 'visible',
      }}
    >
      {/* Search highlights — rendered at the bottom so other overlays stay dominant */}
      {searchHighlights.map((h, idx) => {
        const isActive = idx === activeSearchHighlightIdx;
        const { left: domX, top: domY, width: domW, height: domH } = textBoxOf(h);
        return (
          <rect
            key={`search-${idx}`}
            className="search-highlight"
            x={domX}
            y={domY}
            width={domW}
            height={domH}
            fill={isActive ? 'orange' : 'yellow'}
            fillOpacity={isActive ? '1' : '0.2'}
            stroke={isActive ? 'orange' : 'none'}
            rx="2"
          />
        );
      })}

      {/* Clickable annotation markers — type-specific rendering */}
      {clickableAnnotations.map((mark) => {
        const { left: domX, top: domY, width: domW, height: domH } = boxOf(mark.rect);
        const isSelected = mark.id === selectedAnnotationId;
        const isHovered = mark.id === hoveredMarkId;
        const t = mark.type ?? 'text';
        const hoverHandlers = {
          onMouseEnter: () => setHoveredMarkId(mark.id),
          onMouseLeave: () => setHoveredMarkId(null),
        };

        if (t === 'underline') {
          // Underline: thin colored line along the bottom of the rect in user
          // space, which is not the bottom on screen on a turned page.
          const [ux1, uy1] = at(mark.rect.x, mark.rect.y);
          const [ux2, uy2] = at(mark.rect.x + mark.rect.width, mark.rect.y);
          return (
            <line
              key={mark.id}
              data-testid="annotation-marker"
              x1={ux1}
              y1={uy1}
              x2={ux2}
              y2={uy2}
              stroke={mark.color}
              strokeWidth={isSelected ? 2.5 : isHovered ? 2 : 1.5}
              strokeOpacity={isHovered ? '1' : '0.9'}
              style={{ pointerEvents: 'auto', cursor: 'pointer' }}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        if (t === 'strikeout') {
          // Strikeout: thin colored line through the middle of the rect
          const midY = mark.rect.y + mark.rect.height / 2;
          const [sx1, sy1] = at(mark.rect.x, midY);
          const [sx2, sy2] = at(mark.rect.x + mark.rect.width, midY);
          return (
            <line
              key={mark.id}
              data-testid="annotation-marker"
              x1={sx1}
              y1={sy1}
              x2={sx2}
              y2={sy2}
              stroke={mark.color}
              strokeWidth={isSelected ? 2.5 : isHovered ? 2 : 1.5}
              strokeOpacity={isHovered ? '1' : '0.9'}
              style={{ pointerEvents: 'auto', cursor: 'pointer' }}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        if (t === 'square' || t === 'rectangle') {
          // Rectangle: outline with light fill
          return (
            <rect
              key={mark.id}
              data-testid="annotation-marker"
              x={domX}
              y={domY}
              width={domW}
              height={domH}
              fill={mark.color}
              fillOpacity={isHovered ? '0.15' : '0.08'}
              stroke={mark.color}
              strokeOpacity={isSelected ? '1' : isHovered ? '0.9' : '0.75'}
              strokeWidth={isSelected ? 2 : 1.5}
              rx="1"
              style={{ pointerEvents: 'auto', cursor: 'pointer' }}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        if (t === 'redaction') {
          // Redaction: solid black preview rectangle with dashed border
          return (
            <rect
              key={mark.id}
              data-testid="annotation-marker"
              data-redaction="true"
              x={domX}
              y={domY}
              width={domW}
              height={domH}
              fill="black"
              fillOpacity={isHovered ? '0.85' : '0.7'}
              stroke="black"
              strokeOpacity={isSelected ? '1' : '0.9'}
              strokeWidth={isSelected ? 2 : 1}
              strokeDasharray={isSelected ? 'none' : '4 2'}
              rx="0"
              style={{ pointerEvents: 'auto', cursor: 'pointer' }}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        if (t === 'highlight') {
          // Highlight: filled rect with annotation color at 40% opacity
          return (
            <rect
              key={mark.id}
              data-testid="annotation-marker"
              x={domX}
              y={domY}
              width={domW}
              height={domH}
              fill={mark.color}
              fillOpacity={isHovered ? '0.55' : '0.40'}
              stroke={isSelected ? mark.color : 'none'}
              strokeOpacity={isSelected ? '0.9' : '0'}
              strokeWidth={isSelected ? 1.5 : 0}
              rx="1"
              style={{ pointerEvents: 'auto', cursor: 'pointer' }}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        if (t === 'stamp' || t === 'freetext' || t === 'ink' || t === 'circle' || t === 'line' || t === 'polygon' || t === 'polyline') {
          // The page bitmap already draws these from their appearance stream;
          // the marker is a hit area that only shows itself on hover.
          return (
            <rect
              key={mark.id}
              data-testid="annotation-marker"
              data-annotation-type={t}
              x={domX}
              y={domY}
              width={domW}
              height={domH}
              fill="transparent"
              stroke={isHovered || isSelected ? 'var(--selection-on-page-strong)' : 'none'}
              strokeWidth={1}
              strokeDasharray="3 2"
              style={{ pointerEvents: 'auto', cursor: isSelected && editable ? 'move' : 'pointer' }}
              onPointerDown={isSelected && editable ? (e) => startDrag(e, mark.id, 'move', mark.rect) : undefined}
              onClick={() => { clickMark(mark.id); }}
              {...hoverHandlers}
            />
          );
        }

        // Default (text / other): filled rect with color
        return (
          <rect
            key={mark.id}
            data-testid="annotation-marker"
            x={domX}
            y={domY}
            width={domW}
            height={domH}
            fill={mark.color}
            fillOpacity={isHovered ? '0.35' : '0.25'}
            stroke={mark.color}
            strokeOpacity={isSelected ? '1' : isHovered ? '0.85' : '0.70'}
            strokeWidth={isSelected ? 2 : 1}
            rx="2"
            style={{ pointerEvents: 'auto', cursor: 'pointer' }}
            onClick={() => { clickMark(mark.id); }}
            {...hoverHandlers}
          />
        );
      })}

      {/* Selection frame with corner handles: drag the box to move it, a
          corner to resize it (J-46). Shown only for annotations that move. */}
      {frame && selectedMark && (
        <g data-testid="annotation-selection-frame">
          <rect
            x={boxOf(frame).left}
            y={boxOf(frame).top}
            width={boxOf(frame).width}
            height={boxOf(frame).height}
            fill="var(--selection-on-page-fill)"
            stroke="var(--selection-on-page-strong)"
            strokeWidth="1.5"
            strokeDasharray="4 3"
            style={{ pointerEvents: 'auto', cursor: 'move' }}
            onPointerDown={(e) => startDrag(e, selectedMark.id, 'move', selectedMark.rect)}
            onClick={() => { clickMark(selectedMark.id); }}
          />
          {HANDLES.map(h => {
            // The handle names are corners in user space; on a turned page
            // the 'nw' corner is drawn wherever the page turned it to.
            const [hx, hy] = at(
              h === 'nw' || h === 'sw' ? frame.x : frame.x + frame.width,
              h === 'nw' || h === 'ne' ? frame.y + frame.height : frame.y,
            );
            return (
              <rect
                key={h}
                data-testid={`annotation-resize-handle-${h}`}
                x={hx - 4}
                y={hy - 4}
                width={8}
                height={8}
                fill="white"
                stroke="var(--selection-on-page)"
                strokeWidth="1.5"
                style={{ pointerEvents: 'auto', cursor: h === 'nw' || h === 'se' ? 'nwse-resize' : 'nesw-resize' }}
                onPointerDown={(e) => startDrag(e, selectedMark.id, h, selectedMark.rect)}
              />
            );
          })}
        </g>
      )}

      {/* Active annotation highlight — on top of markers */}
      {highlights.map((h, idx) => {
        const { left: domX, top: domY, width: domW, height: domH } = boxOf(h);
        return (
          <rect
            key={idx}
            data-testid="annotation-highlight"
            x={domX}
            y={domY}
            width={domW}
            height={domH}
            fill="rgba(255, 220, 0, 0.35)"
            rx="2"
          />
        );
      })}

      {/* Draft rectangle preview — shown while the user is dragging the rectangle tool */}
      {draftRect && (
        <rect
          data-testid="annotation-draft-rect"
          x={boxOf(draftRect).left}
          y={boxOf(draftRect).top}
          width={boxOf(draftRect).width}
          height={boxOf(draftRect).height}
          fill="var(--selection-on-page-fill)"
          stroke="var(--selection-on-page-strong)"
          strokeWidth="1.5"
          strokeDasharray="4 3"
          rx="2"
        />
      )}
      {/* Draft stroke preview — the freehand path as it is being drawn */}
      {draftInk && draftInk.length > 1 && (
        <polyline
          data-testid="annotation-draft-ink"
          points={draftInk.map(([x, y]) => at(x, y).join(',')).join(' ')}
          fill="none"
          stroke="var(--selection-on-page-strong)"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      )}
    </svg>
  );
});

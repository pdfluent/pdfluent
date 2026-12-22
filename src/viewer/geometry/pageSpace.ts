// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { useMemo } from 'react';

// Where a point of PDF user space lands on the rendered page (slice S14, #1046).
//
// The renderer draws the page's CropBox, not its MediaBox, and turns it by the
// page's /Rotate. The overlays mapped a widget's rectangle with
// `top = (pageHeight - y1) * zoom` on the MediaBox: right for an upright page
// whose CropBox is the MediaBox, wrong for every other page. A form field on a
// page turned 90 degrees, or on a page cropped away from the origin, sat
// somewhere else than the field the user saw.

/** A rectangle in PDF user space: [x0, y0, x1, y1], y up, corners in any order. */
export type PdfRect = [number, number, number, number];

/** Clockwise page rotation in degrees, as the page's /Rotate after normalising. */
export type PageRotation = 0 | 90 | 180 | 270;

/** The part of user space the renderer shows, and how it is turned. */
export interface PageSpace {
  /** [x0, y0, x1, y1] of the visible box (the CropBox as the renderer uses it). */
  viewBox: PdfRect;
  rotation: PageRotation;
}

/** A box on the rendered page in CSS pixels, from its top-left corner. */
export interface ViewBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Any /Rotate value (a multiple of 90, possibly negative) as 0, 90, 180 or 270. */
export function normaliseRotation(degrees: number | null | undefined): PageRotation {
  const r = ((Math.round((degrees ?? 0) / 90) * 90) % 360 + 360) % 360;
  return r as PageRotation;
}

/**
 * The page space of a page known only by its size: an upright page whose
 * visible box starts at the origin. What every overlay assumed before S14.
 */
export function uprightPageSpace(widthPt: number, heightPt: number): PageSpace {
  return { viewBox: [0, 0, widthPt, heightPt], rotation: 0 };
}

function boxSize(space: PageSpace): { w: number; h: number } {
  const [x0, y0, x1, y1] = space.viewBox;
  return { w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) };
}

/** Size of the rendered page in points: the visible box, turned. */
export function displaySize(space: PageSpace): { width: number; height: number } {
  const { w, h } = boxSize(space);
  return space.rotation === 90 || space.rotation === 270 ? { width: h, height: w } : { width: w, height: h };
}

/** A point of user space to the rendered page, in points from its top-left corner. */
export function pdfPointToView(x: number, y: number, space: PageSpace): [number, number] {
  const { w, h } = boxSize(space);
  const u = x - Math.min(space.viewBox[0], space.viewBox[2]);
  const v = y - Math.min(space.viewBox[1], space.viewBox[3]);
  switch (space.rotation) {
    case 90: return [v, u];
    case 180: return [w - u, v];
    case 270: return [h - v, w - u];
    default: return [u, h - v];
  }
}

/** A point on the rendered page (points from its top-left corner) back to user space. */
export function viewPointToPdf(vx: number, vy: number, space: PageSpace): [number, number] {
  const { w, h } = boxSize(space);
  let u: number;
  let v: number;
  switch (space.rotation) {
    case 90: u = vy; v = vx; break;
    case 180: u = w - vx; v = vy; break;
    case 270: u = w - vy; v = h - vx; break;
    default: u = vx; v = h - vy;
  }
  return [u + Math.min(space.viewBox[0], space.viewBox[2]), v + Math.min(space.viewBox[1], space.viewBox[3])];
}

/** A user-space rectangle to its box on the rendered page, in CSS pixels at `zoom`. */
export function pdfRectToView(rect: PdfRect, space: PageSpace, zoom: number): ViewBox {
  const [ax, ay] = pdfPointToView(rect[0], rect[1], space);
  const [bx, by] = pdfPointToView(rect[2], rect[3], space);
  return {
    left: Math.min(ax, bx) * zoom,
    top: Math.min(ay, by) * zoom,
    width: Math.abs(bx - ax) * zoom,
    height: Math.abs(by - ay) * zoom,
  };
}

/** The page-model fields a page space is made from. */
export interface PageGeometryLike {
  size: { width: number; height: number };
  rotation?: number;
  viewBox?: readonly [number, number, number, number];
}

/**
 * A page's space from the page model: its visible box (the MediaBox size at
 * the origin when the backend sent none) and its rotation.
 */
export function pageSpaceOf(page: PageGeometryLike | undefined, fallbackWidthPt = 595, fallbackHeightPt = 842): PageSpace {
  if (!page) return uprightPageSpace(fallbackWidthPt, fallbackHeightPt);
  const viewBox: PdfRect = page.viewBox
    ? [page.viewBox[0], page.viewBox[1], page.viewBox[2], page.viewBox[3]]
    : [0, 0, page.size.width, page.size.height];
  return { viewBox, rotation: normaliseRotation(page.rotation) };
}

// ---------------------------------------------------------------------------
// S15: the other overlays and the pointer
// ---------------------------------------------------------------------------

/** A rectangle in PDF user space as the text and annotation code carries it. */
export interface PdfXywh {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** `{x, y, width, height}` in user space to its box on the rendered page at `zoom`. */
export function pdfXywhToView(rect: PdfXywh, space: PageSpace, zoom: number): ViewBox {
  return pdfRectToView([rect.x, rect.y, rect.x + rect.width, rect.y + rect.height], space, zoom);
}

/** A point of user space to CSS pixels on the rendered page at `zoom`. */
export function pdfPointToViewPx(x: number, y: number, space: PageSpace, zoom: number): [number, number] {
  const [vx, vy] = pdfPointToView(x, y, space);
  return [vx * zoom, vy * zoom];
}

/** A pointer position (CSS pixels from the page's top-left corner) to user space. */
export function viewPxToPdfPoint(px: number, py: number, space: PageSpace, zoom: number): [number, number] {
  return viewPointToPdf(px / zoom, py / zoom, space);
}

/** Two corners on the rendered page (CSS pixels) to the user-space rectangle between them. */
export function viewPxRectToPdf(ax: number, ay: number, bx: number, by: number, space: PageSpace, zoom: number): PdfXywh {
  const [x0, y0] = viewPxToPdfPoint(ax, ay, space, zoom);
  const [x1, y1] = viewPxToPdfPoint(bx, by, space, zoom);
  return { x: Math.min(x0, x1), y: Math.min(y0, y1), width: Math.abs(x1 - x0), height: Math.abs(y1 - y0) };
}

/** A pointer movement in CSS pixels to the same movement in user space. */
export function viewDeltaToPdf(dxPx: number, dyPx: number, space: PageSpace, zoom: number): { dx: number; dy: number } {
  const [ox, oy] = viewPxToPdfPoint(0, 0, space, zoom);
  const [x, y] = viewPxToPdfPoint(dxPx, dyPx, space, zoom);
  return { dx: x - ox, dy: y - oy };
}

// ---------------------------------------------------------------------------
// Text space: where the engine's text spans are
// ---------------------------------------------------------------------------
//
// The engine's text spans are NOT in user space. Measured at the editor's SDK
// pin (src-tauri test `text_spans_are_in_the_rendered_page_space`): a span's
// x/y is its first glyph's origin on the page as rendered (the CropBox turned
// by /Rotate), in points from the rendered page's bottom-left corner, y up.
// Its width runs along the text and its height across it, whatever the turn;
// `transform` says which way the text runs. On a turned page every glyph that
// does not run left to right on screen comes back as its own span.
//
// So everything built from spans (the text layer, the text structure, its hit
// test and hover boxes, search hits, the paragraph being edited) is in this
// "text space", and the upright mapping on the rendered size is right for it.
// Annotations, form fields and links are in user space and go through the
// page space above; a text selection that becomes an annotation is moved from
// one to the other with `textRectToPdf`.

/** The space the engine's text spans are in: the rendered page, y up from its bottom-left corner. */
export function textSpaceOf(space: PageSpace): PageSpace {
  const { width, height } = displaySize(space);
  return uprightPageSpace(width, height);
}

/** A rectangle in text space to the same rectangle in user space. */
export function textRectToPdf(rect: PdfXywh, space: PageSpace): PdfXywh {
  const { height } = displaySize(space);
  // Text space is y up from the bottom; the view is y down from the top.
  return viewPxRectToPdf(rect.x, height - rect.y - rect.height, rect.x + rect.width, height - rect.y, space, 1);
}

/**
 * Which way a run of text reads on the rendered page, clockwise from left to
 * right, from the span's `transform` ([a b c d e f], text space, y up): 0, 90,
 * 180 or 270. A run that is not within a degree of a quarter turn counts as
 * 0, the placement every run had before S15.
 */
export function runTurnOf(transform: readonly number[] | null | undefined): PageRotation {
  if (!transform || transform.length < 2) return 0;
  const [a, b] = transform as [number, number];
  if (a === 0 && b === 0) return 0;
  // y up in text space, y down on screen: the screen direction is (a, -b).
  const deg = (Math.atan2(-b, a) * 180) / Math.PI;
  const quarter = Math.round(deg / 90) * 90;
  return Math.abs(deg - quarter) <= 1 ? normaliseRotation(quarter) : 0;
}

/**
 * The box a run covers in text space, from the engine's span: its origin
 * (x, y), its length along the text (width) and its size across it (height),
 * and the way it reads (`turn`). For a run that reads left to right this is
 * the span's own rectangle.
 */
export function runBox(x: number, y: number, width: number, height: number, turn: PageRotation): PdfXywh {
  switch (turn) {
    case 90: return { x, y: y - width, width: height, height: width };
    case 180: return { x: x - width, y: y - height, width, height };
    case 270: return { x: x - height, y, width: height, height: width };
    default: return { x, y, width, height };
  }
}

/**
 * Where to put an element that holds a run of text so that it covers the
 * run's box (`rect`, text space) and reads the way the run does.
 *
 * The element is laid out unturned, `width` x `height` (the run's length and
 * size in CSS pixels), with its top-left corner at `left`/`top` on the
 * rendered page, and turned by `rotate` degrees clockwise about that corner
 * (`transform-origin: left top`).
 */
export interface TurnedPlacement {
  left: number;
  top: number;
  width: number;
  height: number;
  rotate: PageRotation;
}

export function runPlacement(rect: PdfXywh, turn: PageRotation, pageHeightPt: number, zoom: number): TurnedPlacement {
  const x0 = rect.x;
  const x1 = rect.x + rect.width;
  const top = pageHeightPt - (rect.y + rect.height);
  const bottom = pageHeightPt - rect.y;
  const along = turn === 90 || turn === 270 ? rect.height : rect.width;
  const across = turn === 90 || turn === 270 ? rect.width : rect.height;
  // The corner of the box that is the run's own top-left corner.
  const [cx, cy] =
    turn === 90 ? [x1, top]
      : turn === 180 ? [x1, bottom]
        : turn === 270 ? [x0, bottom]
          : [x0, top];
  return { left: cx * zoom, top: cy * zoom, width: along * zoom, height: across * zoom, rotate: turn };
}

/** The CSS for a [`TurnedPlacement`]; `extra` transforms run before the turn. */
export function turnedStyle(p: TurnedPlacement, extra?: string): {
  left: number; top: number; transformOrigin: string; transform: string | undefined;
} {
  const parts = [p.rotate ? `rotate(${p.rotate}deg)` : '', extra ?? ''].filter(Boolean);
  return {
    left: p.left,
    top: p.top,
    transformOrigin: 'left top',
    transform: parts.length > 0 ? parts.join(' ') : undefined,
  };
}

/** The page space of an overlay given only a size: upright at the origin. */
export function spaceOr(space: PageSpace | undefined, widthPt: number, heightPt: number): PageSpace {
  return space ?? uprightPageSpace(widthPt, heightPt);
}

/**
 * The same page space object for as long as its values stay the same, so a
 * memoised child (a text run) does not render again because its parent built
 * a fresh page space object.
 */
export function useStablePageSpace(space: PageSpace): PageSpace {
  const [x0, y0, x1, y1] = space.viewBox;
  const rotation = space.rotation;
  return useMemo<PageSpace>(() => ({ viewBox: [x0, y0, x1, y1], rotation }), [x0, y0, x1, y1, rotation]);
}

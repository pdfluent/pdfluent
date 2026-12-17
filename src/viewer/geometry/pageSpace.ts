// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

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

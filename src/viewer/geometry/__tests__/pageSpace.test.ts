// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Slice S14 (#1046 rest): form fields and links sat in the wrong place on a
// page with /Rotate or with a CropBox that does not start at the origin. The
// overlays mapped user space with `top = (pageHeight - y1) * zoom` on the
// MediaBox; the renderer draws the CropBox, turned by /Rotate.
//
// Fixture: MediaBox [0 0 600 800], a 200 x 20 text field at [100 700 300 720],
// near the top-left corner of the upright page. The expected boxes are worked
// out by hand from the rotation (clockwise, as /Rotate is defined), not from
// the code under test.

import { describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

import { FormOverlay } from '../../components/FormOverlay';
import { LinkOverlay } from '../../components/LinkOverlay';
import { TextLayer, clientRectsToPdf } from '../../components/TextLayer';
import { AnnotationOverlay } from '../../components/AnnotationOverlay';
import { ObjectSelectionOverlay } from '../../components/ObjectSelectionOverlay';
import { TauriQueryEngine } from '../../../platform/engine/tauri/TauriQueryEngine';
import { invoke } from '@tauri-apps/api/core';
import type { PdfDocument, TextSpan } from '../../../core/document';
import { hitTestText } from '../../text/textHoverHitTest';
import type { PageTextStructure, TextLineTarget, TextParagraphTarget, TextSpanTarget } from '../../text/textInteractionModel';
import type { FormFieldModelDto } from '../../../lib/tauri-api';
import {
  displaySize,
  normaliseRotation,
  pdfRectToView,
  viewPointToPdf,
  pdfPointToView,
  textRectToPdf,
  viewDeltaToPdf,
  viewPxRectToPdf,
  type PageSpace,
  type PdfRect,
} from '../pageSpace';

const MEDIA: PdfRect = [0, 0, 600, 800];
const FIELD: PdfRect = [100, 700, 300, 720];

const cases: { name: string; space: PageSpace; size: [number, number]; box: [number, number, number, number] }[] = [
  // Upright: 100 from the left, 80 from the top.
  { name: 'upright', space: { viewBox: MEDIA, rotation: 0 }, size: [600, 800], box: [100, 80, 200, 20] },
  // Turned a quarter clockwise: the top edge is now the right edge, so the
  // field stands upright 80 from the right (800 - 80 - 20 = 700) and 100 down.
  { name: '/Rotate 90', space: { viewBox: MEDIA, rotation: 90 }, size: [800, 600], box: [700, 100, 20, 200] },
  // Upside down: near the bottom-right corner.
  { name: '/Rotate 180', space: { viewBox: MEDIA, rotation: 180 }, size: [600, 800], box: [300, 700, 200, 20] },
  // A quarter anticlockwise: the top edge is now the left edge, and the
  // page's left edge is at the bottom (600 - 100 - 200 = 300 down).
  { name: '/Rotate 270', space: { viewBox: MEDIA, rotation: 270 }, size: [800, 600], box: [80, 300, 20, 200] },
  // CropBox [50 100 550 750]: 50 cut off the left, 50 off the top.
  { name: 'offset CropBox', space: { viewBox: [50, 100, 550, 750], rotation: 0 }, size: [500, 650], box: [50, 30, 200, 20] },
  // Both: the cropped page turned a quarter clockwise.
  { name: 'offset CropBox and /Rotate 90', space: { viewBox: [50, 100, 550, 750], rotation: 90 }, size: [650, 500], box: [600, 50, 20, 200] },
];

const field: FormFieldModelDto = {
  name: 'fullName', kind: { type: 'text', multiline: false, comb: false, password: false }, value: null, selectedValues: null,
  defaultValue: null, tooltip: null, readOnly: false, required: false, maxLen: null, quadding: 0,
  da: { fontName: 'Helv', fontSize: 12, color: [0] },
  widgets: [{ pageIndex: 0, rect: FIELD, onState: null, appearanceState: null }],
};
const noop = () => {};

/** left/top/width/height of the first absolutely placed element in `html`. */
function placed(html: string, marker: string): [number, number, number, number] {
  const at = html.indexOf(marker);
  expect(at, `${marker} not rendered`).toBeGreaterThan(-1);
  const tag = html.slice(html.lastIndexOf('<', at), html.indexOf('>', at));
  const px = (prop: string) => Number(new RegExp(`[;"]${prop}:(-?[\\d.]+)px`).exec(tag)?.[1]);
  return [px('left'), px('top'), px('width'), px('height')];
}

/**
 * The box an element covers once its CSS transform is applied: `left`/`top`
 * and the unturned `width` x `height`, turned clockwise by the `rotate(...)`
 * in its transform about its `transform-origin`. Worked out here from what
 * CSS does, not from the mapping under test. An element with no rotation, or
 * one turned about its centre, is handled too.
 */
function rendered(html: string, marker: string, width?: number): [number, number, number, number] {
  const at = html.indexOf(marker);
  expect(at, `${marker} not rendered`).toBeGreaterThan(-1);
  const tag = html.slice(html.lastIndexOf('<', at), html.indexOf('>', at));
  const px = (prop: string) => Number(new RegExp(`[;"]${prop}:(-?[\\d.]+)px`).exec(tag)?.[1]);
  const left = px('left');
  const top = px('top');
  const w = width ?? px('width');
  const h = px('height');
  const deg = Number(/rotate\((-?\d+)deg\)/.exec(tag)?.[1] ?? 0);
  const origin = /transform-origin:left top/.test(tag) ? [0, 0] : [w / 2, h / 2];
  const rad = (deg * Math.PI) / 180;
  const corners = [[0, 0], [w, 0], [0, h], [w, h]].map(([x, y]) => {
    const dx = x! - origin[0]!;
    const dy = y! - origin[1]!;
    return [
      left + origin[0]! + Math.round((dx * Math.cos(rad) - dy * Math.sin(rad)) * 1000) / 1000,
      top + origin[1]! + Math.round((dx * Math.sin(rad) + dy * Math.cos(rad)) * 1000) / 1000,
    ];
  });
  const xs = corners.map(c => c[0]!);
  const ys = corners.map(c => c[1]!);
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)];
}

/** x/y/width/height of the first SVG element carrying `marker`. */
function svgBox(html: string, marker: string): [number, number, number, number] {
  const at = html.indexOf(marker);
  expect(at, `${marker} not rendered`).toBeGreaterThan(-1);
  const tag = html.slice(html.lastIndexOf('<', at), html.indexOf('>', at));
  const attr = (name: string) => Number(new RegExp(`\\s${name}="(-?[\\d.]+)"`).exec(tag)?.[1]);
  return [attr('x'), attr('y'), attr('width'), attr('height')];
}

const FIELD_XYWH = { x: 100, y: 700, width: 200, height: 20 };

/**
 * What the engine reports for "Hello" set at FIELD's lower-left corner,
 * 200 long and 20 high, on a page with this space: the origin on the rendered
 * page, y up, and a transform that reads the way the page turns it.
 */
function engineSpan(space: PageSpace) {
  const [vx, vy] = pdfPointToView(100, 700, space);
  const ox = vx;
  const oy = displaySize(space).height - vy;
  const dir: Record<number, [number, number]> = { 0: [1, 0], 90: [0, -1], 180: [-1, 0], 270: [0, 1] };
  const [a, b] = dir[space.rotation]!;
  return {
    text: 'Hello', x: ox, y: oy, width: 200, height: 20, font_size: 20,
    transform: [a * 0.02, b * 0.02, -b * 0.02, a * 0.02, ox, oy],
  };
}

/** The span as the editor's Tauri engine hands it to the viewer. */
async function ingest(raw: ReturnType<typeof engineSpan>): Promise<TextSpan> {
  vi.mocked(invoke).mockResolvedValueOnce([raw]);
  const result = await new TauriQueryEngine().extractPageTextSpans({} as PdfDocument, 0);
  if (!result.success) throw new Error(String(result.error.message));
  expect(result.value).toHaveLength(1);
  return result.value[0]!;
}

function textStructureAt(rect: typeof FIELD_XYWH): PageTextStructure {
  const source = 'digital' as const;
  const span = { kind: 'span', id: 'p0:s0', source, text: 'Hello', rect, fontSize: 20 } as unknown as TextSpanTarget;
  const line: TextLineTarget = { kind: 'line', id: 'p0:l0', source, spans: [span], rect, baselineY: rect.y };
  const paragraph: TextParagraphTarget = { kind: 'paragraph', id: 'p0:par0', source, lines: [line], rect };
  return { pageIndex: 0, source, spans: [span], lines: [line], paragraphs: [paragraph], blocks: [] } as unknown as PageTextStructure;
}

describe('S14 page space: where user space lands on the rendered page', () => {
  for (const c of cases) {
    it(`${c.name}: rendered size and field box`, () => {
      expect(displaySize(c.space)).toEqual({ width: c.size[0], height: c.size[1] });
      const b = pdfRectToView(FIELD, c.space, 1);
      expect([b.left, b.top, b.width, b.height]).toEqual(c.box);
      expect(pdfRectToView(FIELD, c.space, 2).left).toBe(c.box[0] * 2);
    });

    it(`${c.name}: a point maps back to where it came from`, () => {
      const [vx, vy] = pdfPointToView(123, 456, c.space);
      expect(viewPointToPdf(vx, vy, c.space)).toEqual([123, 456]);
    });

    it(`${c.name}: the form field input is placed on the field`, () => {
      const html = renderToStaticMarkup(createElement(FormOverlay, {
        fields: [field], pageIndex: 0, pageHeightPt: 800, pageSpace: c.space, zoom: 1, values: {}, highlight: false,
        onTextChange: noop, onTextCommit: noop, onCheckbox: noop, onRadio: noop, onChoice: noop,
        onMultiChoice: noop, onTab: noop,
      }));
      expect(rendered(html, 'data-form-field="fullName"')).toEqual(c.box);
      // S15: the text in the field reads along the field, turned with the page.
      const rot = c.space.rotation;
      expect(html.includes(`rotate(${rot}deg)`), `turned ${rot}`).toBe(rot !== 0);
    });

    it(`${c.name}: the link is placed on its rectangle`, () => {
      const html = renderToStaticMarkup(createElement(LinkOverlay, {
        links: [{ pageIndex: 0, rect: FIELD, uri: 'https://example.com' }], pageIndex: 0, pageHeightPt: 800,
        pageSpace: c.space, zoom: 1, highlight: false, onActivate: noop,
      }));
      expect(placed(html, 'data-testid="pdf-link"')).toEqual(c.box);
    });

    // S15: the other overlays on the same page.
    //
    // The engine's text spans are not in user space: a span's x/y is its first
    // glyph's origin on the rendered page, y up from its bottom-left corner,
    // its width runs along the text, and `transform` says which way it reads
    // (src-tauri test text_spans_are_in_the_rendered_page_space, at the SDK
    // pin). `engineSpan` is what the engine gives for "Hello" set at FIELD's
    // lower-left corner, 200 long and 20 high.
    it(`${c.name}: the engine's span becomes a text run on the rendered text`, async () => {
      const span = await ingest(engineSpan(c.space));
      // In text space the run covers the field's box on the rendered page...
      const [l, t, w, h] = c.box;
      expect(span.rect).toEqual({ x: l, y: c.size[1] - t - h, width: w, height: h });
      // ...which is the field's rectangle in user space.
      expect(textRectToPdf(span.rect, c.space)).toEqual(FIELD_XYWH);
      const html = renderToStaticMarkup(createElement(TextLayer, {
        textSpans: [span], pageWidthPt: c.size[0], pageHeightPt: c.size[1], zoom: 1,
      }));
      // The run is scaled to its length (scaleX), so its unturned width is 200.
      expect(rendered(html, 'data-testid="text-span"', 200)).toEqual(c.box);
      expect(html.includes('rotate('), 'turned with the page').toBe(c.space.rotation !== 0);
    });

    it(`${c.name}: a selection over the text marks up the field's rectangle`, () => {
      const [l, t, w, h] = c.box;
      const textRects = clientRectsToPdf([{ left: l + 10, top: t + 20, width: w, height: h }], { left: 10, top: 20 }, c.size[1], 1);
      expect(textRects.map(r => textRectToPdf(r, c.space))).toEqual([FIELD_XYWH]);
    });

    it(`${c.name}: a click on the text finds it`, async () => {
      const span = await ingest(engineSpan(c.space));
      const structure = textStructureAt(span.rect);
      const [l, t, w, h] = c.box;
      const hit = hitTestText((l + w / 2) * 2, (t + h / 2) * 2, structure, c.size[1], 2);
      expect(hit?.paragraph?.id).toBe('p0:par0');
      expect(hitTestText((l + w + 5) * 2, (t + h + 5) * 2, structure, c.size[1], 2)).toBeNull();
    });

    it(`${c.name}: highlights, annotation markers and search hits sit on their rectangle`, () => {
      const [l, t, w, h] = c.box;
      const html = renderToStaticMarkup(createElement(AnnotationOverlay, {
        highlights: [FIELD_XYWH],
        clickableAnnotations: [{ id: 'a1', rect: FIELD_XYWH, color: 'red', type: 'highlight' }],
        // A search hit is a span's rectangle, in text space.
        searchHighlights: [{ x: l, y: c.size[1] - t - h, width: w, height: h }],
        pageWidthPt: c.size[0], pageHeightPt: c.size[1], pageSpace: c.space, zoom: 1,
      }));
      expect(svgBox(html, 'data-testid="annotation-highlight"')).toEqual(c.box);
      expect(svgBox(html, 'data-testid="annotation-marker"')).toEqual(c.box);
      expect(svgBox(html, 'class="search-highlight"')).toEqual(c.box);
    });

    it(`${c.name}: a drawn rectangle and a drag map to user space`, () => {
      const [l, t, w, h] = c.box;
      expect(viewPxRectToPdf((l + w) * 2, (t + h) * 2, l * 2, t * 2, c.space, 2)).toEqual(FIELD_XYWH);
      // A drag along the field on screen moves it along x in user space.
      const [vx, vy] = pdfPointToView(300, 710, c.space);
      const [ox, oy] = pdfPointToView(100, 710, c.space);
      const len = Math.hypot(vx - ox, vy - oy);
      const d = viewDeltaToPdf(((vx - ox) / len) * 10, ((vy - oy) / len) * 10, c.space, 1);
      expect([Math.round(d.dx * 1000) / 1000, Math.round(d.dy * 1000) / 1000]).toEqual([10, 0]);
    });

    it(`${c.name}: the layout object selection box sits on the object`, () => {
      const html = renderToStaticMarkup(createElement(ObjectSelectionOverlay, {
        objects: [{ id: 'o1', type: 'image', rect: FIELD_XYWH, movable: true, resizable: true } as never],
        hoveredId: null, selectedId: null, activeHandle: null, pageHeightPt: c.size[1], pageSpace: c.space, zoom: 1,
        onHover: noop, onSelect: noop, onResizeStart: noop,
      }));
      expect(placed(html, 'data-testid="object-overlay-o1"')).toEqual(c.box);
    });
  }

  it('without a page space the overlays keep the upright mapping', () => {
    const html = renderToStaticMarkup(createElement(FormOverlay, {
      fields: [field], pageIndex: 0, pageHeightPt: 800, zoom: 1, values: {}, highlight: false,
      onTextChange: noop, onTextCommit: noop, onCheckbox: noop, onRadio: noop, onChoice: noop,
      onMultiChoice: noop, onTab: noop,
    }));
    expect(placed(html, 'data-form-field="fullName"')).toEqual([100, 80, 200, 20]);
  });

  it('normalises any /Rotate to 0, 90, 180 or 270', () => {
    expect([0, 90, 180, 270, 360, -90, 450, undefined].map(normaliseRotation)).toEqual([0, 90, 180, 270, 0, 270, 90, 0]);
  });
});

describe('S15 the page space reaches the annotations, the pointer and text markup', () => {
  it('ViewerApp hands the page space to PageCanvas', async () => {
    const { readFileSync } = await import('node:fs');
    const src = readFileSync(new URL('../../ViewerApp.tsx', import.meta.url), 'utf8');
    const at = src.indexOf('<PageCanvas');
    expect(src.slice(at, src.indexOf('/>', at))).toContain('pageSpace={pageSpace}');
  });

  it('PageCanvas maps annotations, the pointer and text markup through it', async () => {
    const { readFileSync } = await import('node:fs');
    const src = readFileSync(new URL('../../components/PageCanvas.tsx', import.meta.url), 'utf8');
    const at = src.indexOf('<AnnotationOverlay');
    expect(src.slice(at, src.indexOf('/>', at))).toContain('pageSpace={space}');
    // Drawn rectangles, redactions and ink strokes are made in user space.
    expect(src).toContain('return viewPxRectToPdf(ax, ay, bx, by, space, zoom);');
    expect(src).toContain('return viewPxToPdfPoint(domX, domY, space, zoom);');
    expect(src).not.toContain('pageHeightPt - (domBottom / zoom)');
    // A selection (text space) becomes markup in user space, from the
    // toolbar and from an active markup tool.
    expect(src).toContain('rects.map(r => textRectToPdf(r, space))');
    expect(src.match(/onSelectionMarkup\?\.\('\w+', selectionToPdf\(rects\)\)/g)?.length).toBe(3);
    expect(src).toContain('onTextSelection(selectionToPdf(rects))');
  });
});

describe('S14 the page model carries the backend page box', () => {
  it('maps view_box and rotation from the backend page info', async () => {
    const { pageGeometryOf } = await import('../../../platform/engine/tauri/pageGeometry');
    expect(pageGeometryOf({ width_pt: 600, height_pt: 800, view_box: [50, 100, 550, 750], rotation: -90 })).toEqual({
      size: { width: 600, height: 800 }, rotation: 270, viewBox: [50, 100, 550, 750],
    });
    // A backend without the fields: upright, box at the origin.
    const old = pageGeometryOf({ width_pt: 600, height_pt: 800 });
    expect(old).toEqual({ size: { width: 600, height: 800 }, rotation: 0 });
  });

  it('a page without a view box is its MediaBox at the origin', async () => {
    const { pageSpaceOf } = await import('../pageSpace');
    expect(pageSpaceOf({ size: { width: 600, height: 800 }, rotation: 90 })).toEqual({ viewBox: [0, 0, 600, 800], rotation: 90 });
    expect(pageSpaceOf(undefined)).toEqual({ viewBox: [0, 0, 595, 842], rotation: 0 });
  });

  it('ViewerApp sizes each page as rendered and hands its space to the form and link overlays', async () => {
    const { readFileSync } = await import('node:fs');
    const src = readFileSync(new URL('../../ViewerApp.tsx', import.meta.url), 'utf8');
    expect(src).toContain('const pageSpace = pageSpaceOf(pdfDoc.pages[i]);');
    expect(src).toContain('const { width: pageW, height: pageH } = displaySize(pageSpace);');
    for (const overlay of ['<FormOverlay', '<LinkOverlay']) {
      const at = src.indexOf(overlay);
      expect(src.slice(at, src.indexOf('/>', at)), overlay).toContain('pageSpace={pageSpace}');
    }
  });
});

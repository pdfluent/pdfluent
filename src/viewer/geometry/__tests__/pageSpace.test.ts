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
import type { FormFieldModelDto } from '../../../lib/tauri-api';
import {
  displaySize,
  normaliseRotation,
  pdfRectToView,
  viewPointToPdf,
  pdfPointToView,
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
      expect(placed(html, 'data-form-field="fullName"')).toEqual(c.box);
    });

    it(`${c.name}: the link is placed on its rectangle`, () => {
      const html = renderToStaticMarkup(createElement(LinkOverlay, {
        links: [{ pageIndex: 0, rect: FIELD, uri: 'https://example.com' }], pageIndex: 0, pageHeightPt: 800,
        pageSpace: c.space, zoom: 1, highlight: false, onActivate: noop,
      }));
      expect(placed(html, 'data-testid="pdf-link"')).toEqual(c.box);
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

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// S10 (#4295/#4296 polish): after Select All every text layer draws its spans
// as selected, from the whole-document state, not from the DOM selection,
// which reaches only the pages mounted at the time. The browser side (a page
// that mounts later, a click ending it) is in
// tests/e2e/text-selection-scroll.spec.ts.

import { afterEach, describe, expect, it } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { TextLayer } from '../TextLayer';
import { endWholeDocumentSelection, selectWholeDocument } from '../../text/wholeDocumentSelection';

const spans = [
  { text: 'First line', rect: { x: 60, y: 700, width: 120, height: 12 }, fontSize: 12 },
  { text: 'Second line', rect: { x: 60, y: 680, width: 130, height: 12 }, fontSize: 12 },
];

function render(): string {
  return renderToStaticMarkup(createElement(TextLayer, {
    textSpans: spans, pageWidthPt: 595, pageHeightPt: 842, zoom: 1, pageIndex: 3,
  }));
}

describe('S10 a text layer shows the whole-document selection', () => {
  afterEach(() => endWholeDocumentSelection());

  it('draws every span as selected while the whole document is selected', () => {
    selectWholeDocument(undefined);
    const html = render();
    expect(html).toContain('data-all-selected="true"');
    expect(html.match(/background-color:var\(--selection-fill/g)?.length).toBe(spans.length);
  });

  it('draws nothing as selected otherwise', () => {
    const html = render();
    expect(html).not.toContain('data-all-selected');
    expect(html).not.toContain('--selection-fill');
  });
});

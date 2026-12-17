// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, it, expect } from 'vitest';

const __dir = dirname(fileURLToPath(import.meta.url));
const viewerV3Css = readFileSync(join(__dir, '../src/styles/viewer-v3.css'), 'utf8');

const textLayerSource = readFileSync(
  new URL('../src/viewer/components/TextLayer.tsx', import.meta.url),
  'utf8'
);

const pageCanvasSource = readFileSync(
  new URL('../src/viewer/components/PageCanvas.tsx', import.meta.url),
  'utf8'
);

const viewerAppSource = [
  '../src/viewer/hooks/usePageNavigation.ts',
  '../src/viewer/hooks/useZoomControls.ts',
  '../src/viewer/hooks/useSidebarState.ts',
  '../src/viewer/hooks/useUndoRedo.ts',
  '../src/viewer/hooks/useSearch.ts',
  '../src/viewer/hooks/useFormFields.ts',
  '../src/viewer/hooks/useModeManager.ts',
  '../src/viewer/hooks/useDocumentLifecycle.ts',
  '../src/viewer/hooks/useCommands.ts',
  '../src/viewer/hooks/useDragDrop.ts',
  '../src/viewer/ViewerSidePanels.tsx',
  '../src/viewer/hooks/useAnnotations.ts',
  '../src/viewer/hooks/useTextInteraction.ts',
  '../src/viewer/hooks/useKeyboardShortcuts.ts',
  '../src/viewer/ViewerApp.tsx',
  '../src/viewer/WelcomeSection.tsx',
].map(p => readFileSync(new URL(p, import.meta.url), 'utf8')).join('\n\n');

const documentModelSource = readFileSync(
  new URL('../src/core/document/model.ts', import.meta.url),
  'utf8'
);

// ---------------------------------------------------------------------------
// TextLayer component
// ---------------------------------------------------------------------------

describe('TextLayer — structure', () => {
  it('has data-testid="text-layer" on root div', () => {
    expect(textLayerSource).toContain('data-testid="text-layer"');
  });

  it('has data-testid="text-span" on each span', () => {
    expect(textLayerSource).toContain('data-testid="text-span"');
  });

  it('root div has position: absolute', () => {
    expect(textLayerSource).toContain("position: 'absolute'");
  });

  it('root div has userSelect: text', () => {
    expect(textLayerSource).toContain("userSelect: 'text'");
  });

  it('root div has pointerEvents: auto', () => {
    expect(textLayerSource).toContain("pointerEvents: 'auto'");
  });

  it('spans have color: transparent', () => {
    expect(textLayerSource).toContain("color: 'transparent'");
  });

  it('spans have cursor: text', () => {
    expect(textLayerSource).toContain("cursor: 'text'");
  });
});

// ---------------------------------------------------------------------------
// TextLayer coordinate transform
// ---------------------------------------------------------------------------

describe('TextLayer — coordinate transform', () => {
  // S15: placed by runPlacement, which turns a run the way it reads; the
  // geometry is pinned in src/viewer/geometry/__tests__/pageSpace.test.ts.
  it('places each run with runPlacement on the rendered page height', () => {
    expect(textLayerSource).toContain('runPlacement(span.rect, span.turn ?? 0, pageHeightPt, zoom)');
  });

  it('an upright run keeps domX = x * zoom, domY = (pageHeightPt - y - h) * zoom', async () => {
    const { runPlacement } = await import('../src/viewer/geometry/pageSpace');
    expect(runPlacement({ x: 10, y: 700, width: 50, height: 12 }, 0, 842, 2)).toEqual({
      left: 20, top: (842 - 700 - 12) * 2, width: 100, height: 24, rotate: 0,
    });
  });

  it('applies zoom to fontSize', () => {
    expect(textLayerSource).toContain('span.fontSize * zoom');
  });
});

// ---------------------------------------------------------------------------
// TextLayer props
// ---------------------------------------------------------------------------

describe('TextLayer — props', () => {
  it('accepts textSpans prop', () => {
    expect(textLayerSource).toContain('textSpans');
  });

  it('accepts pageWidthPt prop', () => {
    expect(textLayerSource).toContain('pageWidthPt');
  });

  it('accepts pageHeightPt prop', () => {
    expect(textLayerSource).toContain('pageHeightPt');
  });

  it('accepts zoom prop', () => {
    expect(textLayerSource).toContain('zoom');
  });
});

// ---------------------------------------------------------------------------
// PageCanvas — wrapping
// ---------------------------------------------------------------------------

describe('PageCanvas — relative container', () => {
  it('has data-testid="page-view" on the relative wrapper', () => {
    expect(pageCanvasSource).toContain('data-testid="page-view"');
  });

  it('page-view wrapper has position: relative', () => {
    expect(pageCanvasSource).toContain("position: 'relative'");
  });

  it('imports TextLayer', () => {
    expect(pageCanvasSource).toContain('TextLayer');
  });

  it('renders TextLayer inside the page-view wrapper', () => {
    const wrapperIdx = pageCanvasSource.indexOf('page-view');
    const textLayerIdx = pageCanvasSource.indexOf('<TextLayer', wrapperIdx);
    expect(textLayerIdx).toBeGreaterThan(wrapperIdx);
  });

  it('accepts textSpans prop', () => {
    expect(pageCanvasSource).toContain('textSpans');
  });

  it('accepts pageWidthPt prop', () => {
    expect(pageCanvasSource).toContain('pageWidthPt');
  });

  it('accepts pageHeightPt prop', () => {
    expect(pageCanvasSource).toContain('pageHeightPt');
  });
});

// ---------------------------------------------------------------------------
// ViewerApp — copy handler and page change
// ---------------------------------------------------------------------------

describe('ViewerApp — text selection wiring', () => {
  it('has handleCopy keydown handler', () => {
    expect(viewerAppSource).toContain('handleCopy');
  });

  it('copy handler checks for metaKey or ctrlKey with key c', () => {
    expect(viewerAppSource).toContain("e.key !== 'c'");
  });

  it('copy handler uses navigator.clipboard.writeText', () => {
    expect(viewerAppSource).toContain('navigator.clipboard.writeText');
  });

  // Issue 4296: the scroll tracker changes the page, so a page change must not
  // clear the selection; it is kept in document coordinates instead
  // (tests/e2e/text-selection-scroll.spec.ts covers the behaviour). Only a new
  // document clears it (tests/viewer-text-spans-bridge.test.ts).
  it('keeps the text selection across page changes', () => {
    expect(viewerAppSource).toContain('useDocumentTextSelection(pageStackEl, pdfDoc?.id)');
  });

  it('passes every mounted page its own textSpans (issue 4296)', () => {
    expect(viewerAppSource).toContain('textSpans={spansForPage(pageSpans, pdfDoc.id, i, pageRevision(revision, i)) ?? NO_SPANS}');
  });

  it('passes pageWidthPt to PageCanvas', () => {
    expect(viewerAppSource).toContain('pageWidthPt=');
  });

  it('passes pageHeightPt to PageCanvas', () => {
    expect(viewerAppSource).toContain('pageHeightPt=');
  });

  it('declares textSpans state', () => {
    expect(viewerAppSource).toContain('const textSpans = useMemo<TextSpan[]>(');
    expect(viewerAppSource).toContain('[pageSpans, setPageSpans] = useState<PageSpanCache>(EMPTY_PAGE_SPANS)');
  });
});

// ---------------------------------------------------------------------------
// TextSpan type in document model
// ---------------------------------------------------------------------------

describe('TextSpan type', () => {
  it('TextSpan interface exists in document model', () => {
    expect(documentModelSource).toContain('TextSpan');
  });

  it('TextSpan has text field', () => {
    const spanIdx = documentModelSource.indexOf('interface TextSpan');
    const textIdx = documentModelSource.indexOf('text:', spanIdx);
    expect(textIdx).toBeGreaterThan(spanIdx);
  });

  it('TextSpan has rect field', () => {
    const spanIdx = documentModelSource.indexOf('interface TextSpan');
    const rectIdx = documentModelSource.indexOf('rect:', spanIdx);
    expect(rectIdx).toBeGreaterThan(spanIdx);
  });

  it('TextSpan has fontSize field', () => {
    const spanIdx = documentModelSource.indexOf('interface TextSpan');
    const fontSizeIdx = documentModelSource.indexOf('fontSize:', spanIdx);
    expect(fontSizeIdx).toBeGreaterThan(spanIdx);
  });
});

// ---------------------------------------------------------------------------
// View-mode text selection — CSS override
// ---------------------------------------------------------------------------

describe('view-mode text selection — CSS override', () => {
  it('viewer-v3.css defines .pdf-text-layer class', () => {
    expect(viewerV3Css).toContain('.pdf-text-layer');
  });

  it('.pdf-text-layer sets -webkit-user-select: text for WKWebView compatibility', () => {
    const classIdx = viewerV3Css.indexOf('.pdf-text-layer');
    expect(classIdx).toBeGreaterThan(-1);
    const classBody = viewerV3Css.slice(classIdx, classIdx + 200);
    expect(classBody).toContain('-webkit-user-select: text');
  });

  it('.pdf-text-layer sets user-select: text for standard compliance', () => {
    const classIdx = viewerV3Css.indexOf('.pdf-text-layer');
    const classBody = viewerV3Css.slice(classIdx, classIdx + 200);
    expect(classBody).toContain('user-select: text');
  });

  it('TextLayer container applies pdf-text-layer class', () => {
    expect(textLayerSource).toContain('className="pdf-text-layer"');
  });

  it('TextLayer container retains inline userSelect: text as non-WebKit fallback', () => {
    expect(textLayerSource).toContain("userSelect: 'text'");
  });

  it('global body rule has user-select: none (UI chrome protection still in place)', () => {
    const globalCss = readFileSync(join(__dir, '../src/styles/global.css'), 'utf8');
    expect(globalCss).toContain('user-select: none');
  });

  it('TextLayer z-index is above TextInteractionOverlay', () => {
    const overlayIdx = pageCanvasSource.indexOf('zIndex: 15');
    const textLayerIdx = pageCanvasSource.indexOf('zIndex: 20');
    expect(overlayIdx).toBeGreaterThan(-1);
    expect(textLayerIdx).toBeGreaterThan(overlayIdx);
  });
});

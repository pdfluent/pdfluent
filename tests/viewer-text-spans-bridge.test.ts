// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { readFileSync } from 'node:fs';
import { describe, it, expect } from 'vitest';

const tauriQuerySource = readFileSync(
  new URL('../src/platform/engine/tauri/TauriQueryEngine.ts', import.meta.url),
  'utf8'
);

const queryInterfaceSource = readFileSync(
  new URL('../src/core/engine/QueryEngine.ts', import.meta.url),
  'utf8'
);

const mockQuerySource = readFileSync(
  new URL('../src/core/engine/mock/MockQueryEngine.ts', import.meta.url),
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

// ---------------------------------------------------------------------------
// QueryEngine interface — extractPageTextSpans declaration
// ---------------------------------------------------------------------------

describe('QueryEngine interface — extractPageTextSpans', () => {
  it('imports TextSpan type from document model', () => {
    expect(queryInterfaceSource).toContain("import type { PdfDocument, TextSpan }");
  });

  it('declares extractPageTextSpans with document and pageIndex parameters', () => {
    expect(queryInterfaceSource).toContain('extractPageTextSpans(');
    expect(queryInterfaceSource).toContain('pageIndex: number');
  });

  it('returns AsyncEngineResult<TextSpan[]>', () => {
    const fnStart = queryInterfaceSource.indexOf('extractPageTextSpans(');
    const fnEnd = queryInterfaceSource.indexOf(';', fnStart) + 1;
    const sig = queryInterfaceSource.slice(fnStart, fnEnd);
    expect(sig).toContain('AsyncEngineResult<TextSpan[]>');
  });
});

// ---------------------------------------------------------------------------
// TauriQueryEngine — extractPageTextSpans implementation
// ---------------------------------------------------------------------------

describe('TauriQueryEngine — extractPageTextSpans', () => {
  it('imports TextSpan type from document model', () => {
    expect(tauriQuerySource).toContain("import type { PdfDocument, TextSpan }");
  });

  it('imports TextSpanInfo from tauri-api (SDK canonical wire type)', () => {
    expect(tauriQuerySource).toContain("import type { TextSpanInfo } from '../../../lib/tauri-api'");
    expect(tauriQuerySource).not.toContain('interface TauriTextSpan');
  });

  it('declares extractPageTextSpans method', () => {
    expect(tauriQuerySource).toContain('async extractPageTextSpans(');
  });

  it('calls invoke get_page_text_spans with pageIndex', () => {
    expect(tauriQuerySource).toContain("invoke<TextSpanInfo[]>('get_page_text_spans'");
    expect(tauriQuerySource).toContain('pageIndex');
  });

  it('maps TauriTextSpan to TextSpan rect shape', () => {
    const fnStart = tauriQuerySource.indexOf('async extractPageTextSpans(');
    const fnEnd = tauriQuerySource.indexOf('\n  }', fnStart) + 4;
    const fnBody = tauriQuerySource.slice(fnStart, fnEnd);
    // The box the run covers, turned the way it reads (S15; pinned in
    // src/viewer/geometry/__tests__/pageSpace.test.ts).
    expect(fnBody).toContain('const turn = runTurnOf(s.transform);');
    expect(fnBody).toContain('rect: runBox(s.x, s.y, s.width, s.height, turn)');
    expect(fnBody).toContain('fontSize: s.font_size');
    expect(fnBody).toContain('text: s.text');
  });

  it('returns success: true with mapped spans array', () => {
    const fnStart = tauriQuerySource.indexOf('async extractPageTextSpans(');
    const fnEnd = tauriQuerySource.indexOf('\n  }', fnStart) + 4;
    const fnBody = tauriQuerySource.slice(fnStart, fnEnd);
    expect(fnBody).toContain('success: true');
    expect(fnBody).toContain('spans.map');
  });

  it('returns internal-error on invoke failure', () => {
    const fnStart = tauriQuerySource.indexOf('async extractPageTextSpans(');
    const fnEnd = tauriQuerySource.indexOf('\n  }', fnStart) + 4;
    const fnBody = tauriQuerySource.slice(fnStart, fnEnd);
    expect(fnBody).toContain("code: 'internal-error'");
  });
});

// ---------------------------------------------------------------------------
// MockQueryEngine — extractPageTextSpans stub
// ---------------------------------------------------------------------------

describe('MockQueryEngine — extractPageTextSpans stub', () => {
  it('imports TextSpan from document model', () => {
    expect(mockQuerySource).toContain("import type { PdfDocument, TextSpan }");
  });

  it('has extractPageTextSpans method', () => {
    expect(mockQuerySource).toContain('extractPageTextSpans()');
  });

  it('returns empty array on success (no-op mock)', () => {
    const fnStart = mockQuerySource.indexOf('extractPageTextSpans()');
    const fnEnd = mockQuerySource.indexOf('\n  }', fnStart) + 4;
    const fnBody = mockQuerySource.slice(fnStart, fnEnd);
    expect(fnBody).toContain('success: true');
    expect(fnBody).toContain('value: []');
  });
});

// ---------------------------------------------------------------------------
// ViewerApp — text span fetch wiring
// ---------------------------------------------------------------------------

describe('ViewerApp — text span fetch effect', () => {
  it('calls extractPageTextSpans on engine.query', () => {
    expect(viewerAppSource).toContain('engine.query.extractPageTextSpans(pdfDoc, spanPage)');
  });

  it('stores result.value in the per-page span cache on success', () => {
    const effectStart = viewerAppSource.indexOf('engine.query.extractPageTextSpans(pdfDoc, spanPage)');
    const effectBlock = viewerAppSource.slice(effectStart - 200, effectStart + 700);
    expect(effectBlock).toContain('result.success');
    expect(effectBlock).toContain('storePageSpans(cache, {');
    expect(effectBlock).toContain('spans: result.value');
  });

  it('clears the spans and the selection on a document change, not on a page change (issue 4296)', () => {
    // A scroll moves the current page. Clearing the selection then took away
    // a selection the reader had just made on the page being scrolled from.
    const clearAt = viewerAppSource.indexOf('window.getSelection()?.removeAllRanges()');
    const clearBlock = viewerAppSource.slice(clearAt - 200, clearAt + 80);
    expect(clearBlock).toContain('setPageSpans(EMPTY_PAGE_SPANS)');
    expect(clearBlock).toContain('}, [pdfDoc?.id]);');
    const fetchAt = viewerAppSource.indexOf('engine.query.extractPageTextSpans(pdfDoc, spanPage)');
    const fetchEffect = viewerAppSource.slice(viewerAppSource.lastIndexOf('useEffect(', fetchAt), fetchAt);
    expect(fetchEffect).not.toContain('removeAllRanges');
  });

  it('has cancellation guard to prevent stale setState', () => {
    const effectStart = viewerAppSource.indexOf('Fetch positioned text spans');
    // v2: the dependency array gained `documentVersion` (forces refetch
    // after page-mutation commands). Match the closing brace with any
    // dependency suffix.
    const closingMatch = viewerAppSource.slice(effectStart).search(/\}, \[pageIndex, pdfDoc\?\.id[^\]]*\]\)/);
    const effectEnd = effectStart + closingMatch + 60;
    const effectBlock = viewerAppSource.slice(effectStart, effectEnd);
    expect(effectBlock).toContain('cancelled = true');
    expect(effectBlock).toContain('!cancelled');
  });

  it('refetches on a document change and on a change to a page in the render window only', () => {
    // #402: the third dependency used to be the document-wide counter, so an
    // edit anywhere re-extracted the spans of the page being looked at. It is
    // now the revisions of the pages in the render window.
    expect(viewerAppSource).toContain('.map(i => `${i}:${pageRevision(revision, i)}`)');
    expect(viewerAppSource).toContain('[pageIndex, pdfDoc?.id, renderRadius, spanWindowRevisions]');
  });

  it('extracts spans for every page in the render window, not only the current page (issue 4296)', () => {
    const fetchAt = viewerAppSource.indexOf('engine.query.extractPageTextSpans(pdfDoc, spanPage)');
    const effectBlock = viewerAppSource.slice(viewerAppSource.lastIndexOf('useEffect(', fetchAt), fetchAt);
    expect(effectBlock).toContain('pagesMissingSpans(pageSpans, pdfDoc.id, currentPage, radius, pageCount,');
    expect(effectBlock).toContain('for (const { pageIndex: spanPage, revision: revisionAtRequest } of missing)');
  });

  it('guards on pdfDoc and engine before invoking', () => {
    const effectStart = viewerAppSource.indexOf('Fetch positioned text spans');
    // v2: the dependency array gained `documentVersion` (forces refetch
    // after page-mutation commands). Match the closing brace with any
    // dependency suffix.
    const closingMatch = viewerAppSource.slice(effectStart).search(/\}, \[pageIndex, pdfDoc\?\.id[^\]]*\]\)/);
    const effectEnd = effectStart + closingMatch + 60;
    const effectBlock = viewerAppSource.slice(effectStart, effectEnd);
    expect(effectBlock).toContain('if (!pdfDoc || !engine) return');
  });
});

// ---------------------------------------------------------------------------
// Payload shape contract — TextSpan coordinate spec
// ---------------------------------------------------------------------------

describe('TextSpan coordinate contract', () => {
  it('TextLayer applies PDF-to-DOM y-flip: domY = (pageHeightPt - y - height) * zoom', () => {
    const textLayerSource = readFileSync(
      new URL('../src/viewer/components/TextLayer.tsx', import.meta.url),
      'utf8'
    );
    // y origin flip: PDF y-up → DOM y-down, in runPlacement (S15)
    expect(textLayerSource).toContain('runPlacement(span.rect, span.turn ?? 0, pageHeightPt, zoom)');
    const pageSpaceSource = readFileSync(new URL('../src/viewer/geometry/pageSpace.ts', import.meta.url), 'utf8');
    expect(pageSpaceSource).toContain('const top = pageHeightPt - (rect.y + rect.height);');
  });

  it('AnnotationOverlay uses same coordinate transform for consistency', () => {
    const overlaySource = readFileSync(
      new URL('../src/viewer/components/AnnotationOverlay.tsx', import.meta.url),
      'utf8'
    );
    // Search hits are span rects: the same text-space mapping (S15).
    expect(overlaySource).toContain('pdfXywhToView(r, uprightPageSpace(pageWidthPt, pageHeightPt), zoom)');
  });
});

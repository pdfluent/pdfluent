// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import { readFileSync } from 'node:fs';
import { describe, it, expect } from 'vitest';

const overlaySource = readFileSync(
  new URL('../src/viewer/components/AnnotationOverlay.tsx', import.meta.url),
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

// ---------------------------------------------------------------------------
// AnnotationOverlay component
// ---------------------------------------------------------------------------

describe('AnnotationOverlay — structure', () => {
  it('has data-testid="annotation-overlay" on svg root', () => {
    expect(overlaySource).toContain('data-testid="annotation-overlay"');
  });

  it('has data-testid="annotation-highlight" on each rect', () => {
    expect(overlaySource).toContain('data-testid="annotation-highlight"');
  });

  it('is an SVG element', () => {
    expect(overlaySource).toContain('<svg');
  });

  it('svg has position: absolute', () => {
    expect(overlaySource).toContain("position: 'absolute'");
  });

  it('svg has pointerEvents: none', () => {
    expect(overlaySource).toContain("pointerEvents: 'none'");
  });

  it('highlight rects use rgba yellow fill', () => {
    expect(overlaySource).toContain('rgba(255, 220, 0, 0.35)');
  });

  it('highlight rects have rx="2" for rounded corners', () => {
    expect(overlaySource).toContain('rx="2"');
  });
});

// ---------------------------------------------------------------------------
// AnnotationOverlay coordinate transform
// ---------------------------------------------------------------------------

describe('AnnotationOverlay — coordinate transform', () => {
  // S15: through the page's visible box and rotation; the geometry is pinned
  // in src/viewer/geometry/__tests__/pageSpace.test.ts.
  it('maps each highlight through the page space', () => {
    expect(overlaySource).toContain('boxOf(h)');
    expect(overlaySource).toContain('pdfXywhToView(r, space, zoom)');
  });

  it('upright, the mapping is x * zoom and (pageHeightPt - y - h) * zoom', async () => {
    const { pdfXywhToView, uprightPageSpace } = await import('../src/viewer/geometry/pageSpace');
    expect(pdfXywhToView({ x: 10, y: 700, width: 50, height: 12 }, uprightPageSpace(595, 842), 2)).toEqual({
      left: 20, top: (842 - 700 - 12) * 2, width: 100, height: 24,
    });
  });
});

// ---------------------------------------------------------------------------
// AnnotationOverlay props
// ---------------------------------------------------------------------------

describe('AnnotationOverlay — props', () => {
  it('accepts highlights prop', () => {
    expect(overlaySource).toContain('highlights');
  });

  it('accepts pageWidthPt prop', () => {
    expect(overlaySource).toContain('pageWidthPt');
  });

  it('accepts pageHeightPt prop', () => {
    expect(overlaySource).toContain('pageHeightPt');
  });

  it('accepts zoom prop', () => {
    expect(overlaySource).toContain('zoom');
  });
});

// ---------------------------------------------------------------------------
// PageCanvas — AnnotationOverlay integration
// ---------------------------------------------------------------------------

describe('PageCanvas — AnnotationOverlay integration', () => {
  it('imports AnnotationOverlay', () => {
    expect(pageCanvasSource).toContain('AnnotationOverlay');
  });

  it('renders AnnotationOverlay inside page-view wrapper', () => {
    const wrapperIdx = pageCanvasSource.indexOf('page-view');
    const overlayIdx = pageCanvasSource.indexOf('<AnnotationOverlay', wrapperIdx);
    expect(overlayIdx).toBeGreaterThan(wrapperIdx);
  });

  it('AnnotationOverlay rendered before TextLayer (lower z-index)', () => {
    const overlayIdx = pageCanvasSource.indexOf('<AnnotationOverlay');
    const textLayerIdx = pageCanvasSource.indexOf('<TextLayer');
    expect(overlayIdx).toBeLessThan(textLayerIdx);
  });

  it('passes highlights prop to AnnotationOverlay', () => {
    const overlayIdx = pageCanvasSource.indexOf('<AnnotationOverlay');
    const end = pageCanvasSource.indexOf('/>', overlayIdx);
    const block = pageCanvasSource.slice(overlayIdx, end);
    expect(block).toContain('highlights={highlights}');
  });

  it('accepts highlights prop', () => {
    expect(pageCanvasSource).toContain('highlights');
  });
});

// ---------------------------------------------------------------------------
// ViewerApp — activeHighlights wiring
// ---------------------------------------------------------------------------

describe('ViewerApp — activeHighlights wiring', () => {
  it('computes activeHighlights with useMemo', () => {
    expect(viewerAppSource).toContain('activeHighlights');
    expect(viewerAppSource).toContain('useMemo');
  });

  it('guards on activeCommentIdx < 0', () => {
    expect(viewerAppSource).toContain('activeCommentIdx < 0');
  });

  it('checks c.pageIndex !== pageIndex before highlighting', () => {
    expect(viewerAppSource).toContain('c.pageIndex !== pageIndex');
  });

  it('guards against missing rect', () => {
    expect(viewerAppSource).toContain('c.rect');
  });

  it('passes highlights to PageCanvas', () => {
    expect(viewerAppSource).toContain('highlights={isCurrentPage ? activeHighlights : []}');
  });
});

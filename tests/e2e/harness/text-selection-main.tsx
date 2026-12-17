// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Browser harness for tests/e2e/text-selection-scroll.spec.ts: the real
// TextLayer and selection wiring in a page stack shaped like ViewerApp's
// (render window of one page around the current one, scroll tracker, spans
// fetched async for every page in the window and kept in the same per-page
// cache). Browser mode has no text engine, so the spans are synthetic. Each
// page keeps a selection toolbar marker the way PageCanvas keeps its toolbar,
// and Cmd/Ctrl+A goes through the same Select All module as the app (S10).

import { useEffect, useRef, useState } from 'react';
import ReactDOM from 'react-dom/client';
import { TextLayer } from '../../../src/viewer/components/TextLayer';
import type { TextSpan } from '../../../src/core/document';
import { useDocumentTextSelection } from '../../../src/viewer/hooks/useDocumentTextSelection';
import { endWholeDocumentSelection, selectWholeDocument } from '../../../src/viewer/text/wholeDocumentSelection';
import {
  EMPTY_PAGE_SPANS,
  pagesMissingSpans,
  spansForPage,
  storePageSpans,
  type PageSpanCache,
} from '../../../src/viewer/text/pageTextSpans';

const PAGES = 8;
const W = 595;
const H = 842;
const RADIUS = 1;
const NO_SPANS: TextSpan[] = [];

function spansFor(page: number): TextSpan[] {
  return Array.from({ length: 20 }, (_, l) => ({
    text: `Page ${page + 1} line ${l + 1} lorem ipsum`,
    rect: { x: 60, y: H - 60 - l * 36 - 14, width: 220, height: 14 },
    fontSize: 12,
  }));
}

/**
 * One mounted page, holding its selection toolbar state the way PageCanvas
 * does: it is gone when the page leaves the render window. The toolbar is a
 * marker carrying the text it would copy.
 */
function HarnessPage({ index, spans }: { index: number; spans: TextSpan[] }) {
  const [popup, setPopup] = useState<{ text: string } | null>(null);
  return (
    <>
      <TextLayer
        pageIndex={index}
        textSpans={spans}
        pageWidthPt={W}
        pageHeightPt={H}
        zoom={1}
        onSelectionPopup={info => setPopup({ text: info.text })}
      />
      {popup && (
        <div
          data-testid="text-selection-toolbar"
          data-copy-text={popup.text}
          style={{ position: 'absolute', top: 0, right: 0, width: 40, height: 20, background: '#333' }}
          onMouseDown={e => e.stopPropagation()}
        />
      )}
    </>
  );
}

// The Select All wiring of useKeyboardShortcuts: Cmd/Ctrl+A selects the whole
// document, a click or another key ends it.
window.addEventListener('keydown', e => {
  if ((e.metaKey || e.ctrlKey) && e.key === 'a') {
    e.preventDefault();
    selectWholeDocument();
  } else if (!['Meta', 'Control', 'Shift', 'Alt'].includes(e.key)) {
    endWholeDocumentSelection();
  }
});
window.addEventListener('mousedown', () => endWholeDocumentSelection());

function Harness() {
  const [pageIndex, setPageIndex] = useState(0);
  const [pageSpans, setPageSpans] = useState<PageSpanCache>(EMPTY_PAGE_SPANS);
  const canvasRef = useRef<HTMLDivElement>(null);
  const pageRefs = useRef<(HTMLDivElement | null)[]>([]);
  const [stackEl, setStackEl] = useState<HTMLDivElement | null>(null);
  useDocumentTextSelection(stackEl, 'doc');
  (window as unknown as { __current: number }).__current = pageIndex;

  // ViewerApp: fetch spans for every page in the render window (async, like
  // the engine) into the per-page cache.
  useEffect(() => {
    const missing = pagesMissingSpans(pageSpans, 'doc', pageIndex, RADIUS, PAGES, () => 0);
    if (missing.length === 0) return;
    const timers = missing.map(({ pageIndex: p }) => setTimeout(() => {
      setPageSpans(cache => storePageSpans(cache, {
        documentId: 'doc', pageIndex: p, revision: 0, spans: spansFor(p), currentPage: pageIndex, radius: RADIUS,
      }));
    }, 10));
    return () => timers.forEach(clearTimeout);
  }, [pageIndex]);

  // ViewerApp: scroll tracker.
  useEffect(() => {
    const c = canvasRef.current!;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const onScroll = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        const cr = c.getBoundingClientRect();
        const mid = cr.top + cr.height / 2;
        let best = 0;
        let bestDist = Infinity;
        pageRefs.current.forEach((el, i) => {
          if (!el) return;
          const r = el.getBoundingClientRect();
          const d = Math.abs(r.top + r.height / 2 - mid);
          if (d < bestDist) { bestDist = d; best = i; }
        });
        setPageIndex(best);
      }, 30);
    };
    c.addEventListener('scroll', onScroll, { passive: true });
    return () => c.removeEventListener('scroll', onScroll);
  }, []);

  return (
    <div ref={canvasRef} className="canvas" style={{ position: 'fixed', inset: 0, overflow: 'auto', background: '#ddd' }}>
      <div ref={setStackEl} className="v3-page-stack">
        {Array.from({ length: PAGES }, (_, i) => {
          return (
            <div
              key={i}
              ref={el => { pageRefs.current[i] = el; }}
              data-page-index={i}
              style={{ position: 'relative', width: W, height: H, margin: '0 auto 16px', background: '#fff' }}
            >
              {Math.abs(i - pageIndex) <= RADIUS && (
                <HarnessPage index={i} spans={spansForPage(pageSpans, 'doc', i, 0) ?? NO_SPANS} />
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(<Harness />);

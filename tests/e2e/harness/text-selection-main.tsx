// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// Browser harness for tests/e2e/text-selection-scroll.spec.ts: the real
// TextLayer and selection wiring in a page stack shaped like ViewerApp's
// (render window of one page around the current one, scroll tracker, spans
// fetched async for the current page and cached). Browser mode has no text
// engine, so the spans are synthetic.

import { useEffect, useRef, useState } from 'react';
import ReactDOM from 'react-dom/client';
import { TextLayer } from '../../../src/viewer/components/TextLayer';
import type { TextSpan } from '../../../src/core/document';
import { useDocumentTextSelection } from '../../../src/viewer/hooks/useDocumentTextSelection';
import { textSpansForPage } from '../../../src/viewer/text/documentTextSelection';

const PAGES = 8;
const W = 595;
const H = 842;
const RADIUS = 1;

function spansFor(page: number): TextSpan[] {
  return Array.from({ length: 20 }, (_, l) => ({
    text: `Page ${page + 1} line ${l + 1} lorem ipsum`,
    rect: { x: 60, y: H - 60 - l * 36 - 14, width: 220, height: 14 },
    fontSize: 12,
  }));
}

function Harness() {
  const [pageIndex, setPageIndex] = useState(0);
  const [textSpans, setTextSpans] = useState<TextSpan[]>([]);
  const canvasRef = useRef<HTMLDivElement>(null);
  const pageRefs = useRef<(HTMLDivElement | null)[]>([]);
  const cacheRef = useRef(new Map<number, TextSpan[]>());
  const [stackEl, setStackEl] = useState<HTMLDivElement | null>(null);
  useDocumentTextSelection(stackEl, 'doc');
  (window as unknown as { __current: number }).__current = pageIndex;

  // ViewerApp: fetch spans for the current page (async, like the engine), cache them.
  useEffect(() => {
    setTextSpans(cacheRef.current.get(pageIndex) ?? []);
    const t = setTimeout(() => {
      const spans = spansFor(pageIndex);
      cacheRef.current.set(pageIndex, spans);
      setTextSpans(spans);
    }, 10);
    return () => clearTimeout(t);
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
          const isCurrentPage = i === pageIndex;
          return (
            <div
              key={i}
              ref={el => { pageRefs.current[i] = el; }}
              data-page-index={i}
              style={{ position: 'relative', width: W, height: H, margin: '0 auto 16px', background: '#fff' }}
            >
              {Math.abs(i - pageIndex) <= RADIUS && (
                <TextLayer
                  pageIndex={i}
                  textSpans={textSpansForPage(isCurrentPage, textSpans, cacheRef.current.get(i))}
                  pageWidthPt={W}
                  pageHeightPt={H}
                  zoom={1}
                />
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(<Harness />);

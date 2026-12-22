// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import type { LinkAnnotationDto } from '../../lib/tauri-api';
import { pdfRectToView, uprightPageSpace, type PageSpace } from '../geometry/pageSpace';

/**
 * Clickable layer for `/Link` annotations carrying a URI action. The container
 * is pointer-transparent; only the link rects capture clicks, and activation is
 * routed through the capability-trust flow (ask-on-first-use). Rendered above
 * the page bitmap but below the form inputs.
 */

interface LinkOverlayProps {
  links: LinkAnnotationDto[];
  pageIndex: number;
  pageHeightPt: number;
  /** The page's visible box and rotation (S14); upright at the origin without it. */
  pageSpace?: PageSpace;
  zoom: number;
  /** When true, draw a faint affordance so links are discoverable. */
  highlight: boolean;
  onActivate: (uri: string) => void;
}

export function LinkOverlay({
  links,
  pageIndex,
  pageHeightPt,
  pageSpace,
  zoom,
  highlight,
  onActivate,
}: LinkOverlayProps) {
  const space = pageSpace ?? uprightPageSpace(0, pageHeightPt);
  const onPage = links.filter(l => l.pageIndex === pageIndex);
  if (onPage.length === 0) return null;

  return (
    <div
      data-testid="link-overlay"
      style={{ position: 'absolute', inset: 0, pointerEvents: 'none', zIndex: 22 }}
    >
      {onPage.map((link, i) => {
        const box = pdfRectToView(link.rect, space, zoom);
        return (
          <button
            key={`${link.uri}#${i}`}
            type="button"
            data-testid="pdf-link"
            title={link.uri}
            onClick={() => onActivate(link.uri)}
            style={{
              position: 'absolute',
              left: box.left,
              top: box.top,
              width: box.width,
              height: box.height,
              padding: 0,
              margin: 0,
              border: 'none',
              background: highlight ? 'var(--selection-on-page-fill)' : 'transparent',
              cursor: 'pointer',
              pointerEvents: 'auto',
            }}
          />
        );
      })}
    </div>
  );
}

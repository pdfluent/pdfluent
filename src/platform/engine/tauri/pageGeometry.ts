// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import type { Page } from '../../../core/document';
import { normaliseRotation } from '../../../viewer/geometry/pageSpace';

/** Page geometry as the backend reports it (`PageInfo` in pdf_engine.rs). */
export interface TauriPageGeometry {
  width_pt: number;
  height_pt: number;
  /** Visible box [x0, y0, x1, y1]; absent from a backend before S14. */
  view_box?: [number, number, number, number];
  /** Clockwise /Rotate; absent from a backend before S14. */
  rotation?: number;
}

/** The page model's size, rotation and visible box from the backend's page info. */
export function pageGeometryOf(p: TauriPageGeometry): Pick<Page, 'size' | 'rotation' | 'viewBox'> {
  return {
    size: { width: p.width_pt, height: p.height_pt },
    rotation: normaliseRotation(p.rotation),
    ...(p.view_box ? { viewBox: p.view_box } : {}),
  };
}

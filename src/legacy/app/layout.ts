// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Zoom limits, panel widths, the sidebar width and the fit-to-width scale.

export const MIN_SCALE = 0.25;
export const MAX_SCALE = 5.0;
export const SCALE_STEP = 0.25;
export const DEFAULT_SCALE = 1.5;
export const MIN_SIDEBAR_WIDTH = 148;
export const MAX_SIDEBAR_WIDTH = 232;
export const SIDEBAR_WIDTH_STEP = 14;
export const DEFAULT_SIDEBAR_WIDTH = 170;
export const SIDEBAR_WIDTH_STORAGE_KEY = "pdfluent:sidebar-width";
export const FORM_PANEL_WIDTH_PX = 300;
export const COMMENTS_PANEL_WIDTH_PX = 320;
export const ADMIN_PANEL_WIDTH_PX = 300;
export const FIT_WIDTH_VIEWER_GUTTER_PX = 72;

export function clampSidebarWidth(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_SIDEBAR_WIDTH;
  return Math.max(MIN_SIDEBAR_WIDTH, Math.min(value, MAX_SIDEBAR_WIDTH));
}

export interface FitWidthScaleInput {
  pageWidthPt: number;
  viewportWidthPx: number;
  sidebarVisible: boolean;
  sidebarWidthPx: number;
  formPanelVisible: boolean;
  hasFormPanel: boolean;
  commentsPanelVisible: boolean;
  hasCommentsPanel: boolean;
  adminPanelVisible: boolean;
}

export function calculateFitToWidthScale(input: FitWidthScaleInput): number {
  if (!Number.isFinite(input.pageWidthPt) || input.pageWidthPt <= 0) {
    return 1;
  }

  const sidebarWidth = input.sidebarVisible ? Math.max(0, input.sidebarWidthPx) : 0;
  const formPanelWidth =
    input.formPanelVisible && input.hasFormPanel ? FORM_PANEL_WIDTH_PX : 0;
  const commentsPanelWidth =
    input.commentsPanelVisible && input.hasCommentsPanel ? COMMENTS_PANEL_WIDTH_PX : 0;
  const adminPanelWidth = input.adminPanelVisible ? ADMIN_PANEL_WIDTH_PX : 0;
  const reservedWidth =
    sidebarWidth +
    formPanelWidth +
    commentsPanelWidth +
    adminPanelWidth +
    FIT_WIDTH_VIEWER_GUTTER_PX;
  const availableViewerWidth = Math.max(240, input.viewportWidthPx - reservedWidth);
  const nextScale = availableViewerWidth / input.pageWidthPt;

  if (!Number.isFinite(nextScale) || nextScale <= 0) {
    return 1;
  }

  return Math.max(MIN_SCALE, Math.min(nextScale, MAX_SCALE));
}

export function readSidebarWidth(): number {
  try {
    const raw = localStorage.getItem(SIDEBAR_WIDTH_STORAGE_KEY);
    if (!raw) return DEFAULT_SIDEBAR_WIDTH;

    const parsed = Number.parseInt(raw, 10);
    return clampSidebarWidth(parsed);
  } catch {
    return DEFAULT_SIDEBAR_WIDTH;
  }
}

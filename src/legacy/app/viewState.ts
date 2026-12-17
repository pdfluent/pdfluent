// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Per-document view state kept in localStorage.

export type ViewMode = "single" | "continuous";

export interface PersistedViewState {
  currentPage: number;
  scale: number;
  viewMode: ViewMode;
}

export function getViewStateKey(filePath: string): string {
  return `pdfluent:view-state:${encodeURIComponent(filePath)}`;
}

export function isViewMode(value: unknown): value is ViewMode {
  return value === "single" || value === "continuous";
}

export function readViewState(filePath: string): PersistedViewState | null {
  try {
    const raw = localStorage.getItem(getViewStateKey(filePath));
    if (!raw) return null;

    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return null;

    const candidate = parsed as Record<string, unknown>;
    const currentPage = candidate.currentPage;
    const scale = candidate.scale;
    const viewMode = candidate.viewMode;

    if (
      typeof currentPage !== "number" ||
      !Number.isFinite(currentPage) ||
      typeof scale !== "number" ||
      !Number.isFinite(scale) ||
      !isViewMode(viewMode)
    ) {
      return null;
    }

    return {
      currentPage,
      scale,
      viewMode,
    };
  } catch {
    return null;
  }
}

export function persistViewState(filePath: string, state: PersistedViewState): void {
  localStorage.setItem(getViewStateKey(filePath), JSON.stringify(state));
}

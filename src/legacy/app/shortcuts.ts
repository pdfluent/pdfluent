// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Platform-aware keyboard shortcut matching.

import type { PlatformTheme } from "../App";

export interface ShortcutKeyEvent {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}

export function isPrimaryModifierPressed(
  platformTheme: PlatformTheme,
  event: ShortcutKeyEvent,
): boolean {
  return platformTheme === "mac" ? event.metaKey : event.ctrlKey;
}

export function matchesPrimaryShortcut(
  platformTheme: PlatformTheme,
  event: ShortcutKeyEvent,
  key: string,
  options: { shift?: boolean; alt?: boolean } = {},
): boolean {
  const normalizedKey = event.key.toLowerCase();
  const normalizedTarget = key.toLowerCase();
  if (!isPrimaryModifierPressed(platformTheme, event)) {
    return false;
  }
  const requireShift = options.shift ?? false;
  const requireAlt = options.alt ?? false;
  if (event.shiftKey !== requireShift) {
    return false;
  }
  if (event.altKey !== requireAlt) {
    return false;
  }
  return normalizedKey === normalizedTarget;
}

export function matchesUndoShortcut(
  platformTheme: PlatformTheme,
  event: ShortcutKeyEvent,
): boolean {
  return matchesPrimaryShortcut(platformTheme, event, "z");
}

export function matchesRedoShortcut(
  platformTheme: PlatformTheme,
  event: ShortcutKeyEvent,
): boolean {
  if (platformTheme === "mac") {
    return matchesPrimaryShortcut(platformTheme, event, "z", { shift: true });
  }
  return (
    matchesPrimaryShortcut(platformTheme, event, "y") ||
    matchesPrimaryShortcut(platformTheme, event, "z", { shift: true })
  );
}

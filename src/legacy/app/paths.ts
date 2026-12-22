// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Path naming for the shell's safe writes.

import { exists, remove } from "@tauri-apps/plugin-fs";

export function replaceFileExtension(path: string, extensionWithDot: string): string {
  return path.replace(/\.[^./]+$/i, extensionWithDot);
}

export function createSafeWritePaths(path: string): { backupPath: string; tempPath: string } {
  const nonce = `${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
  return {
    backupPath: `${path}.pdfluent-backup`,
    tempPath: `${path}.pdfluent-temp-${nonce}`,
  };
}

export function createRecoverySnapshotPath(path: string): string {
  return `${path}.pdfluent-recovery`;
}

export async function removeIfExists(path: string): Promise<void> {
  if (await exists(path)) {
    await remove(path);
  }
}

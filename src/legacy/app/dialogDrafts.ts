// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Shapes and default drafts of the shell's dialogs.

import { replaceFileExtension } from "./paths";

export type AppDialogMode = "prompt" | "confirm" | "alert";

export interface AppDialogRequest {
  mode: AppDialogMode;
  title: string;
  description?: string;
  defaultValue?: string;
  placeholder?: string;
  inputType?: "text" | "password";
  confirmLabel?: string;
  cancelLabel?: string;
}

export interface AppDialogState {
  mode: AppDialogMode;
  title: string;
  description: string;
  value: string;
  placeholder: string;
  inputType: "text" | "password";
  confirmLabel: string;
  cancelLabel: string;
}

export interface AppDialogResult {
  confirmed: boolean;
  value: string;
}

export interface SignDialogDraft {
  certPath: string;
  password: string;
  signerName: string;
  reason: string;
  location: string;
  contactInfo: string;
  x: string;
  y: string;
  width: string;
  height: string;
}

export function createDefaultSignDialogDraft(): SignDialogDraft {
  return {
    certPath: "",
    password: "",
    signerName: "PDFluent Signer",
    reason: "Approved",
    location: "EU",
    contactInfo: "",
    x: "36",
    y: "36",
    width: "220",
    height: "70",
  };
}

export interface ProtectDialogDraft {
  userPassword: string;
  ownerPassword: string;
}

export function createDefaultProtectDialogDraft(): ProtectDialogDraft {
  return {
    userPassword: "",
    ownerPassword: "",
  };
}

export interface WatermarkDialogDraft {
  text: string;
  opacity: string;
  rotationDegrees: string;
  fontSize: string;
}

export function createDefaultWatermarkDialogDraft(): WatermarkDialogDraft {
  return {
    text: "CONFIDENTIAL",
    opacity: "0.2",
    rotationDegrees: "30",
    fontSize: "42",
  };
}

export interface AddImageDialogDraft {
  imagePath: string;
  x: string;
  y: string;
  width: string;
  height: string;
  opacity: string;
  rotationDegrees: string;
  layerOrder: "front" | "back";
}

export function createDefaultAddImageDialogDraft(): AddImageDialogDraft {
  return {
    imagePath: "",
    x: "36",
    y: "36",
    width: "220",
    height: "160",
    opacity: "1",
    rotationDegrees: "0",
    layerOrder: "front",
  };
}

export interface RemoveImageAreaDialogDraft {
  x: string;
  y: string;
  width: string;
  height: string;
}

export function createDefaultRemoveImageAreaDialogDraft(): RemoveImageAreaDialogDraft {
  return {
    x: "36",
    y: "36",
    width: "220",
    height: "160",
  };
}

export interface RedactionDialogDraft {
  regions: string;
}

export function createDefaultRedactionDialogDraft(): RedactionDialogDraft {
  return {
    regions: "36,36,220,24,REDACTED",
  };
}

export interface ExportEncryptedCopyDialogDraft {
  outputPath: string;
  passphrase: string;
  confirmPassphrase: string;
}

export function createDefaultExportEncryptedCopyDialogDraft(
  filePath: string | null,
): ExportEncryptedCopyDialogDraft {
  return {
    outputPath: filePath ? filePath.replace(/\.pdf$/i, ".pdfluent.enc") : "",
    passphrase: "",
    confirmPassphrase: "",
  };
}

export interface ImportEncryptedCopyDialogDraft {
  encryptedPath: string;
  outputPath: string;
  passphrase: string;
}

export function createDefaultImportEncryptedCopyDialogDraft(): ImportEncryptedCopyDialogDraft {
  return {
    encryptedPath: "",
    outputPath: "",
    passphrase: "",
  };
}

export type ExportImageFormat = "png" | "jpg";

export interface ExportImagesDialogDraft {
  format: ExportImageFormat;
  scale: string;
  jpegQuality: string;
  outputPath: string;
}

export function createDefaultExportImagesDialogDraft(
  filePath: string | null,
): ExportImagesDialogDraft {
  return {
    format: "png",
    scale: "2",
    jpegQuality: "0.9",
    outputPath: filePath ? replaceFileExtension(filePath, ".png") : "",
  };
}

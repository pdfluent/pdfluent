// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.
//
// LEGACY — V1 shell, reachable only via ?legacy. Split out of src/legacy/App.tsx
// (#1704) without a change in behaviour. Parsers for the text fields of the shell's dialogs.

import type { RedactionRegion } from "../../lib/pdf-manipulator";

export function parseNumberInput(value: string | null, fallback: number): number {
  if (value === null) return fallback;
  const parsed = Number.parseFloat(value);
  if (!Number.isFinite(parsed)) return fallback;
  return parsed;
}

export function parseBooleanInput(value: string | null, fallback: boolean): boolean {
  if (value === null) return fallback;
  const normalized = value.trim().toLowerCase();
  if (normalized === "1" || normalized === "true" || normalized === "yes") {
    return true;
  }
  if (normalized === "0" || normalized === "false" || normalized === "no") {
    return false;
  }
  return fallback;
}

export function parseLayerOrderInput(
  value: string | null,
  fallback: "front" | "back" = "front",
): "front" | "back" {
  if (value === null) return fallback;
  const normalized = value.trim().toLowerCase();
  if (normalized === "front") return "front";
  if (normalized === "back") return "back";
  return fallback;
}

export function parseRedactionRegions(input: string): RedactionRegion[] {
  return input
    .split(";")
    .map((part) => part.trim())
    .filter((part) => part.length > 0)
    .map((part) => {
      const [xRaw, yRaw, widthRaw, heightRaw, labelRaw] = part.split(",");
      const x = Number.parseFloat(xRaw ?? "");
      const y = Number.parseFloat(yRaw ?? "");
      const width = Number.parseFloat(widthRaw ?? "");
      const height = Number.parseFloat(heightRaw ?? "");

      if (
        !Number.isFinite(x) ||
        !Number.isFinite(y) ||
        !Number.isFinite(width) ||
        !Number.isFinite(height) ||
        width <= 0 ||
        height <= 0
      ) {
        throw new Error(
          "Invalid redaction format. Use x,y,width,height or x,y,width,height,label",
        );
      }

      return {
        x,
        y,
        width,
        height,
        label: labelRaw?.trim() || undefined,
      };
    });
}

export function parseRectInput(input: string, fallbackLabel = "rectangle"): {
  x: number;
  y: number;
  width: number;
  height: number;
} {
  const [xRaw, yRaw, widthRaw, heightRaw] = input
    .split(",")
    .map((part) => part.trim());
  const x = Number.parseFloat(xRaw ?? "");
  const y = Number.parseFloat(yRaw ?? "");
  const width = Number.parseFloat(widthRaw ?? "");
  const height = Number.parseFloat(heightRaw ?? "");

  if (
    !Number.isFinite(x) ||
    !Number.isFinite(y) ||
    !Number.isFinite(width) ||
    !Number.isFinite(height) ||
    width <= 0 ||
    height <= 0
  ) {
    throw new Error(
      `Invalid ${fallbackLabel} format. Use x,y,width,height with positive size.`,
    );
  }

  return {
    x,
    y,
    width,
    height,
  };
}

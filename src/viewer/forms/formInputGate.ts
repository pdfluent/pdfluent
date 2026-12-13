// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

import type { ViewerMode } from '../types';
import type { AnnotationTool } from '../components/ModeToolbar';

/**
 * Whether AcroForm fields accept input: the FormOverlay is mounted. Only in
 * read and forms mode, and only while no annotation tool has pointer priority.
 */
export function formInputActive(mode: ViewerMode, activeAnnotationTool: AnnotationTool): boolean {
  return (mode === 'read' || mode === 'forms') && !activeAnnotationTool;
}

/**
 * Whether the FormBar ("N fields · click to fill") is shown. It promises the
 * fields can be filled, so it follows the overlay gate exactly (#1046: it was
 * shown in every mode but organize, listing fields nobody could type into).
 */
export function formBarVisible(mode: ViewerMode, activeAnnotationTool: AnnotationTool): boolean {
  return formInputActive(mode, activeAnnotationTool);
}

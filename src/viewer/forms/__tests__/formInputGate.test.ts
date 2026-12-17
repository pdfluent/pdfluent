// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// #1046: the form bar listed the fields ("click to fill") in modes where the
// overlay was not mounted, so nothing could be typed. With a one-field
// AcroForm, the bar shows exactly when the overlay renders an input.
//
// The expectations are a fixed table, not the gate itself: the first version
// of this test derived "typeable" from formInputActive and compared it with
// formBarVisible, which is formInputActive, so it passed whatever the gate said.

import { describe, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

import { FormOverlay } from '../../components/FormOverlay';
import { formBarVisible, formInputActive } from '../formInputGate';
import type { FormFieldModelDto } from '../../../lib/tauri-api';
import type { ViewerMode } from '../../types';
import type { AnnotationTool } from '../../components/ModeToolbar';

const field: FormFieldModelDto = {
  name: 'fullName', kind: { type: 'text', multiline: false, comb: false, password: false }, value: null, selectedValues: null,
  defaultValue: null, tooltip: null, readOnly: false, required: false, maxLen: null, quadding: 0,
  da: { fontName: 'Helv', fontSize: 12, color: [0] },
  widgets: [{ pageIndex: 0, rect: [72, 700, 300, 720], onState: null, appearanceState: null }],
};
const noop = () => {};

function overlayHtml(mode: ViewerMode, tool: AnnotationTool): string {
  if (!formInputActive(mode, tool)) return '';
  return renderToStaticMarkup(createElement(FormOverlay, {
    fields: [field], pageIndex: 0, pageHeightPt: 792, zoom: 1, values: {}, highlight: false,
    onTextChange: noop, onTextCommit: noop, onCheckbox: noop, onRadio: noop, onChoice: noop,
    onMultiChoice: noop, onTab: noop,
  }));
}

const modes: ViewerMode[] = ['read', 'review', 'edit', 'sign', 'organize', 'forms', 'protect', 'convert'];
const tools: AnnotationTool[] = [null, 'highlight', 'ink'];

/** Where a field can be typed into: read and forms mode, with no tool armed. */
function expectedTypeable(mode: ViewerMode, tool: AnnotationTool): boolean {
  return (mode === 'read' || mode === 'forms') && tool === null;
}

const viewerAppSource = readFileSync(new URL('../../ViewerApp.tsx', import.meta.url), 'utf8');

describe('form bar follows the input gate (#1046)', () => {
  it('fixture renders a typeable input in read mode', () => {
    expect(overlayHtml('read', null)).toMatch(/<input[^>]*/);
  });
  for (const mode of modes) {
    for (const tool of tools) {
      const want = expectedTypeable(mode, tool);
      it(`${mode} / ${tool ?? 'no tool'}: ${want ? 'input and bar' : 'neither'}`, () => {
        expect(/<(input|textarea)\b/.test(overlayHtml(mode, tool))).toBe(want);
        expect(formBarVisible(mode, tool)).toBe(want);
      });
    }
  }

  it('ViewerApp mounts the overlay and the bar through these gates', () => {
    const overlayAt = viewerAppSource.indexOf('<FormOverlay');
    expect(viewerAppSource.slice(overlayAt - 200, overlayAt)).toContain('formInputActive(mode, activeAnnotationTool)');
    const barAt = viewerAppSource.indexOf('<FormBar');
    expect(viewerAppSource.slice(barAt - 200, barAt)).toContain('formBarVisible(mode, activeAnnotationTool)');
  });
});

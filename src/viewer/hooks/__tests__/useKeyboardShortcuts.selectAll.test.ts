// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// #4295: Select All selected only the current page. Only the current page has
// spans in its text layer and pages outside the render window are not mounted
// at all, so a DOM Range can never span the document. Cmd/Ctrl+A now marks a
// document-wide selection, and Cmd/Ctrl+C right after it copies the text of
// every page through the engine instead of the DOM selection.

import { describe, it, expect, vi, beforeEach } from 'vitest';
import { reactForHooks, installFakeWindow, keyEvent, type FakeWindow } from './hookHarness';

vi.mock('react', async (orig) => reactForHooks(await orig()));
vi.mock('../../state/printFlow', () => ({ printDocument: vi.fn(async () => undefined) }));

import { useKeyboardShortcuts } from '../useKeyboardShortcuts';
import {
  endWholeDocumentSelection,
  isWholeDocumentSelected,
  subscribeWholeDocumentSelection,
} from '../../text/wholeDocumentSelection';

function useMountedShortcuts(copyDocumentText: () => Promise<void>) {
  const noop = () => undefined;
  useKeyboardShortcuts({
    pageCount: 12,
    pageIndex: 4,
    setPageIndex: noop,
    isSearchOpen: false,
    searchResults: [],
    nextSearchResult: noop,
    prevSearchResult: noop,
    selectedTextTarget: null,
    editingTextTargetId: null,
    handleEditEntry: noop,
    mode: 'read',
    formFields: [],
    activeFieldIdx: -1,
    handleFieldNav: noop,
    setZoom: noop,
    onUndo: noop,
    onRedo: noop,
    handleSaveAs: async () => undefined,
    setExportOpen: noop,
    setCommandPaletteOpen: noop,
    setIsSearchOpen: noop,
    setShortcutSheetOpen: noop,
    setMode: noop,
    setLeftRailOpen: noop,
    setGoToPageOpen: noop,
    isSavingRef: { current: false },
    handleNextComment: noop,
    handlePrevComment: noop,
    copyDocumentText,
  });
}

describe('#4295 Select All covers every page, not only the current one', () => {
  let win: FakeWindow;
  beforeEach(() => {
    win = installFakeWindow();
    endWholeDocumentSelection();
  });

  it('Cmd+A then Cmd+C copies the whole document through the engine', () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const selectAll = keyEvent({ key: 'a', metaKey: true });
    win.fire('keydown', selectAll);
    expect(selectAll.defaultPrevented).toBe(true);
    const c = keyEvent({ key: 'c', metaKey: true });
    win.fire('keydown', c);
    expect(copy).toHaveBeenCalledTimes(1);
    expect(c.defaultPrevented).toBe(true);
  });

  it('Ctrl+A works the same on Windows', () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    win.fire('keydown', keyEvent({ key: 'a', ctrlKey: true }));
    win.fire('keydown', keyEvent({ key: 'c', ctrlKey: true }));
    expect(copy).toHaveBeenCalledTimes(1);
  });

  it('a click after Select All ends the document-wide selection', () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    win.fire('keydown', keyEvent({ key: 'a', metaKey: true }));
    win.fire('mousedown', {});
    win.fire('keydown', keyEvent({ key: 'c', metaKey: true }));
    expect(copy).not.toHaveBeenCalled();
  });

  it('Cmd+C without Select All leaves the ordinary selection copy alone', () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    win.fire('keydown', keyEvent({ key: 'c', metaKey: true }));
    expect(copy).not.toHaveBeenCalled();
  });
});

// S10: the whole-document state is what every text layer draws from, so it
// has to be set by Select All and ended exactly when the copy path ends it.
describe('S10 Select All sets the state the text layers draw', () => {
  let win: FakeWindow;
  beforeEach(() => {
    win = installFakeWindow();
    endWholeDocumentSelection();
  });

  it('Cmd+A sets it and tells the subscribers; Cmd+C keeps it', () => {
    useMountedShortcuts(vi.fn(async () => undefined));
    const seen: boolean[] = [];
    const off = subscribeWholeDocumentSelection(() => seen.push(isWholeDocumentSelected()));
    win.fire('keydown', keyEvent({ key: 'a', metaKey: true }));
    expect(isWholeDocumentSelected()).toBe(true);
    win.fire('keydown', keyEvent({ key: 'c', metaKey: true }));
    expect(isWholeDocumentSelected()).toBe(true);
    off();
    expect(seen).toEqual([true]);
  });

  it('a click ends it', () => {
    useMountedShortcuts(vi.fn(async () => undefined));
    win.fire('keydown', keyEvent({ key: 'a', ctrlKey: true }));
    win.fire('mousedown', {});
    expect(isWholeDocumentSelected()).toBe(false);
  });

  it('another key (a Tab into a field) ends it', () => {
    useMountedShortcuts(vi.fn(async () => undefined));
    win.fire('keydown', keyEvent({ key: 'a', ctrlKey: true }));
    win.fire('keydown', keyEvent({ key: 'Tab' }));
    expect(isWholeDocumentSelected()).toBe(false);
  });
});

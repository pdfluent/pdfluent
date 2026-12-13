// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// #4295: ⌘A / Ctrl+A must select the whole document, not just the page whose
// text layer happens to be mounted. Only the current page has a text layer, so
// a DOM range alone can never reach the other pages; copying after Select All
// must hand over the text of every page.

import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { reactForHooks, installFakeWindow, keyEvent, type FakeWindow } from './hookHarness';

vi.mock('react', async (orig) => reactForHooks(await orig()));
vi.mock('../../state/printFlow', () => ({ printDocument: vi.fn(async () => undefined) }));

import { useKeyboardShortcuts } from '../useKeyboardShortcuts';

const PAGE_1 = 'First page text';
const DOCUMENT = 'First page text\n\n\f\n\nSecond page text';

/** One mounted text layer (the current page) with a single span. */
function installFakeDom(win: object) {
  const textNode = { textContent: PAGE_1 };
  const span = { firstChild: textNode };
  const layer = { querySelectorAll: () => [span] };
  let selected = '';
  const selection = {
    removeAllRanges: () => { selected = ''; },
    addRange: () => { selected = PAGE_1; },
    toString: () => selected,
  };
  (win as { getSelection: () => unknown }).getSelection = () => selection;
  vi.stubGlobal('document', {
    querySelectorAll: (q: string) => (q === '.pdf-text-layer' ? [layer] : []),
    createRange: () => ({ setStart: () => undefined, setEnd: () => undefined }),
  });
  const writes: string[] = [];
  vi.stubGlobal('navigator', { clipboard: { writeText: vi.fn(async (t: string) => { writes.push(t); }) } });
  return { writes, select: (t: string) => { selected = t; } };
}

function useShortcutsUnderTest(getDocumentText: () => Promise<string>) {
  const noop = () => undefined;
  useKeyboardShortcuts({
    pageCount: 2, pageIndex: 0, setPageIndex: noop,
    isSearchOpen: false, searchResults: [], nextSearchResult: noop, prevSearchResult: noop,
    selectedTextTarget: null, editingTextTargetId: null, handleEditEntry: noop,
    mode: 'read', formFields: [], activeFieldIdx: -1, handleFieldNav: noop, setZoom: noop,
    onUndo: noop, onRedo: noop, handleSaveAs: async () => undefined,
    setExportOpen: noop, setCommandPaletteOpen: noop, setIsSearchOpen: noop,
    setShortcutSheetOpen: noop, setMode: noop, setLeftRailOpen: noop, setGoToPageOpen: noop,
    isSavingRef: { current: false }, handleNextComment: noop, handlePrevComment: noop,
    getDocumentText,
  });
}

const flush = () => new Promise(r => setTimeout(r, 0));

describe('#4295 Select All selects the whole document', () => {
  let win: FakeWindow;
  let dom: ReturnType<typeof installFakeDom>;
  beforeEach(() => {
    win = installFakeWindow();
    dom = installFakeDom((globalThis as unknown as { window: object }).window);
  });
  afterEach(() => { vi.unstubAllGlobals(); });

  it('Ctrl+A then Ctrl+C copies the text of every page, not only the current one', async () => {
    const getDocumentText = vi.fn(async () => DOCUMENT);
    useShortcutsUnderTest(getDocumentText);
    const selectAll = keyEvent({ key: 'a', ctrlKey: true });
    win.fire('keydown', selectAll);
    expect(selectAll.defaultPrevented).toBe(true);
    const copy = keyEvent({ key: 'c', ctrlKey: true });
    win.fire('keydown', copy);
    await flush();
    expect(getDocumentText).toHaveBeenCalledTimes(1);
    expect(dom.writes).toEqual([DOCUMENT]);
    expect(copy.defaultPrevented).toBe(true);
  });

  it('a new selection after Select All copies just that selection', async () => {
    const getDocumentText = vi.fn(async () => DOCUMENT);
    useShortcutsUnderTest(getDocumentText);
    win.fire('keydown', keyEvent({ key: 'a', ctrlKey: true }));
    win.fire('mousedown', {});
    dom.select('page');
    win.fire('keydown', keyEvent({ key: 'c', metaKey: true }));
    await flush();
    expect(getDocumentText).not.toHaveBeenCalled();
    expect(dom.writes).toEqual(['page']);
  });

  it('a plain selection without Select All copies just that selection', async () => {
    const getDocumentText = vi.fn(async () => DOCUMENT);
    useShortcutsUnderTest(getDocumentText);
    dom.select('text');
    win.fire('keydown', keyEvent({ key: 'c', ctrlKey: true }));
    await flush();
    expect(getDocumentText).not.toHaveBeenCalled();
    expect(dom.writes).toEqual(['text']);
  });
});

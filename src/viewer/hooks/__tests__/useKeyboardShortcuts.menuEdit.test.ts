// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// S9 (#4295 follow-up): Edit > Select All and Edit > Copy in the native menu
// were PredefinedMenuItems, which act on the DOM selection only and never
// reach the whole-document selection Cmd/Ctrl+A sets. They are now our own
// items that send `menu-event` with `edit_select_all` / `edit_copy`, and the
// keyboard hook answers them the same way it answers the keys.

import { describe, it, expect, vi, beforeEach } from 'vitest';
import { reactForHooks, installFakeWindow, keyEvent, type FakeWindow } from './hookHarness';

type MenuHandler = (event: { payload: string }) => void;
const menu = vi.hoisted(() => ({ handlers: [] as Array<(event: { payload: string }) => void> }));

vi.mock('react', async (orig) => reactForHooks(await orig()));
vi.mock('../../state/printFlow', () => ({ printDocument: vi.fn(async () => undefined) }));
vi.mock('../../../lib/tauri-detection', () => ({ isTauriRuntime: () => true }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (name: string, handler: MenuHandler) => {
    if (name === 'menu-event') menu.handlers.push(handler);
    return () => undefined;
  }),
}));

import { useKeyboardShortcuts } from '../useKeyboardShortcuts';
import { endWholeDocumentSelection } from '../../text/wholeDocumentSelection';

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

async function menuClicker(): Promise<(id: string) => void> {
  // The listener is attached after a dynamic import.
  await vi.waitFor(() => { expect(menu.handlers.length).toBe(1); });
  const handler = menu.handlers[0]!;
  return (id: string) => handler({ payload: id });
}

describe('S9 native Edit menu: Select All and Copy reach the whole document', () => {
  let win: FakeWindow;
  beforeEach(() => {
    menu.handlers.length = 0;
    // The Select All state is module-level (wholeDocumentSelection.ts, S10)
    // and the hook harness runs no effect cleanup: start every case without it.
    endWholeDocumentSelection();
    win = installFakeWindow();
  });

  it('Edit > Select All then Edit > Copy copies every page through the engine', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    menuClick('edit_select_all');
    menuClick('edit_copy');
    expect(copy).toHaveBeenCalledTimes(1);
  });

  it('Edit > Select All then Cmd+C copies every page', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    menuClick('edit_select_all');
    const c = keyEvent({ key: 'c', metaKey: true });
    win.fire('keydown', c);
    expect(copy).toHaveBeenCalledTimes(1);
    expect(c.defaultPrevented).toBe(true);
  });

  it('Cmd+A then Edit > Copy copies every page', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    win.fire('keydown', keyEvent({ key: 'a', metaKey: true }));
    menuClick('edit_copy');
    expect(copy).toHaveBeenCalledTimes(1);
  });

  it('Edit > Copy without Select All does not copy the whole document', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    menuClick('edit_copy');
    expect(copy).not.toHaveBeenCalled();
  });

  it('a click after Edit > Select All ends the document-wide selection', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    menuClick('edit_select_all');
    win.fire('mousedown', {});
    menuClick('edit_copy');
    expect(copy).not.toHaveBeenCalled();
  });

  it('other menu ids are left to the app', async () => {
    const copy = vi.fn(async () => undefined);
    useMountedShortcuts(copy);
    const menuClick = await menuClicker();
    menuClick('view_zoom_in');
    menuClick('edit_copy');
    expect(copy).not.toHaveBeenCalled();
  });
});

describe('S9 the menu ids agree between the native menu and the hook', () => {
  it('src-tauri/src/lib.rs builds Copy and Select All with the ids the hook listens to', async () => {
    const { readFileSync } = await import('node:fs');
    const { EDIT_COPY_MENU_ID, EDIT_SELECT_ALL_MENU_ID } = await import('../useKeyboardShortcuts');
    const lib = readFileSync('src-tauri/src/lib.rs', 'utf8');
    expect(lib).toContain(`const EDIT_COPY_MENU_ID: &str = "${EDIT_COPY_MENU_ID}";`);
    expect(lib).toContain(`const EDIT_SELECT_ALL_MENU_ID: &str = "${EDIT_SELECT_ALL_MENU_ID}";`);
    expect(lib).not.toMatch(/PredefinedMenuItem::(copy|select_all)\(/);
  });
});

// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// S11: the Tauri profile reported engineVersion '1.0.0', a hard-coded value
// with a TODO. It now asks the backend (`get_sdk_version`, sdk_version.rs),
// which reports the pdf-engine version the build was linked against, so the
// value is the one Cargo.lock pins.

import { describe, it, expect, vi, beforeEach } from 'vitest';
import { readFileSync } from 'node:fs';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

import {
  TauriCapabilityRegistry,
  loadEngineVersion,
  resetEngineVersionForTests,
  ENGINE_VERSION_UNKNOWN,
} from '../capabilities/profiles';

/** The `version` of the `pdf-engine` package in src-tauri/Cargo.lock. */
function pdfEngineVersionInCargoLock(): string {
  const lock = readFileSync('src-tauri/Cargo.lock', 'utf8');
  const pkg = lock.split('[[package]]').find(block => /\nname = "pdf-engine"\n/.test(block));
  const version = pkg?.match(/\nversion = "([^"]+)"/)?.[1];
  if (!version) throw new Error('pdf-engine not found in src-tauri/Cargo.lock');
  return version;
}

/** What sdk_version.rs returns: the same Cargo.lock entry, read at build time. */
function rustSourceReadsTheLock(): boolean {
  const build = readFileSync('src-tauri/build.rs', 'utf8');
  const cmd = readFileSync('src-tauri/src/sdk_version.rs', 'utf8');
  const lib = readFileSync('src-tauri/src/lib.rs', 'utf8');
  return build.includes('PDF_ENGINE_VERSION')
    && cmd.includes('env!("PDF_ENGINE_VERSION")')
    && /generate_handler!\[[\s\S]*sdk_version::get_sdk_version[\s\S]*\]/.test(lib);
}

describe('S11 the Tauri profile reports the real SDK version', () => {
  beforeEach(() => {
    invoke.mockReset();
    resetEngineVersionForTests();
  });

  it('engineVersion comes from the backend and equals the pdf-engine version in Cargo.lock', async () => {
    const locked = pdfEngineVersionInCargoLock();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_sdk_version') return locked;
      throw new Error(`unexpected command ${cmd}`);
    });
    await expect(loadEngineVersion()).resolves.toBe(locked);
    expect(invoke.mock.calls[0]?.[0]).toBe('get_sdk_version');
    expect(new TauriCapabilityRegistry().engineVersion).toBe(locked);
  });

  it('the backend command reads that same Cargo.lock entry', () => {
    expect(rustSourceReadsTheLock()).toBe(true);
  });

  it('before the backend answers, or when it fails, the version is unknown rather than invented', async () => {
    expect(new TauriCapabilityRegistry().engineVersion).toBe(ENGINE_VERSION_UNKNOWN);
    invoke.mockRejectedValue(new Error('no backend'));
    await expect(loadEngineVersion()).resolves.toBe(ENGINE_VERSION_UNKNOWN);
    expect(new TauriCapabilityRegistry().engineVersion).toBe(ENGINE_VERSION_UNKNOWN);
  });
});

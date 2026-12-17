// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

// The Sign panel names why a PKCS#12 file did not load: a wrong password says
// wrong password, and a certificate the engine cannot use carries the engine's
// reason instead of "Failed to load PKCS#12 certificate".

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { describe, expect, it } from 'vitest';

import en from '../../../i18n/locales/en.json';
import {
  SIGN_CERTIFICATE_UNUSABLE,
  SIGN_WRONG_PASSWORD,
  signFailureMessage,
} from '../signFailure';

/** A stand-in for i18next's `t` over the English strings. */
function t(key: string, values: Record<string, string> = {}): string {
  const template = key
    .split('.')
    .reduce<unknown>((node, part) => (node as Record<string, unknown>)[part], en);
  if (typeof template !== 'string') throw new Error(`no string at ${key}`);
  return template.replace(/\{\{(\w+)\}\}/g, (_, name: string) => values[name] ?? '');
}

describe('signFailureMessage', () => {
  it('says wrong password for a MAC that does not verify', () => {
    const message = signFailureMessage(
      `${SIGN_WRONG_PASSWORD} (the PKCS#12 MAC does not verify)`,
      t,
    );
    expect(message).toBe(en.editorV3.esign.signWrongPassword);
    expect(message.toLowerCase()).toContain('password');
  });

  it('carries the engine reason for a certificate it cannot use', () => {
    const message = signFailureMessage(
      `${SIGN_CERTIFICATE_UNUSABLE}: unsupported PKCS#12 MAC digest`,
      t,
    );
    expect(message).toContain('unsupported PKCS#12 MAC digest');
    expect(message).not.toContain('Failed to load PKCS#12 certificate');
    expect(message.toLowerCase()).not.toContain('password');
  });

  it('keeps any other failure as it came', () => {
    expect(signFailureMessage('Failed to write signed PDF: disk full', t)).toBe(
      'Signing failed: Failed to write signed PDF: disk full',
    );
  });

  it('matches the prefixes the backend writes', () => {
    const rust = readFileSync(join(__dirname, '../../../../src-tauri/src/pdf_engine.rs'), 'utf8');
    expect(rust).toContain(`pub const SIGN_WRONG_PASSWORD: &str = "${SIGN_WRONG_PASSWORD}";`);
    expect(rust).toContain(`pub const SIGN_CERTIFICATE_UNUSABLE: &str = "${SIGN_CERTIFICATE_UNUSABLE}";`);
  });
});

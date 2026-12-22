// Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
//
// This software is proprietary. The PDFluent application is free to use,
// including for commercial purposes. Redistribution, or extraction or reuse
// of its components (including the embedded PDF engine), requires a licence.
// See https://pdfluent.com/license for terms.

/**
 * What the Sign panel says when `sign_pdf` fails.
 *
 * Every PKCS#12 failure used to reach the user as "Failed to load PKCS#12
 * certificate: ...", so a certificate whose MAC the engine does not implement
 * read like a mistyped password. The backend (`OpenDocument::sign`) now starts
 * its message with one of two prefixes; the panel turns a wrong password into
 * a sentence in the user's language and keeps the engine's reason for the
 * rest. The prefixes are the Rust constants of the same name, and a test holds
 * the two copies together.
 */

/** `SIGN_WRONG_PASSWORD` in src-tauri/src/pdf_engine.rs. */
export const SIGN_WRONG_PASSWORD = 'Wrong password for the PKCS#12 certificate';

/** `SIGN_CERTIFICATE_UNUSABLE` in src-tauri/src/pdf_engine.rs; the reason follows `": "`. */
export const SIGN_CERTIFICATE_UNUSABLE = 'This PKCS#12 certificate cannot be used';

type Translate = (key: string, values?: Record<string, string>) => string;

/** The toast text for a failed `sign_pdf`, from the backend's error message. */
export function signFailureMessage(raw: string, t: Translate): string {
  if (raw.startsWith(SIGN_WRONG_PASSWORD)) {
    return t('editorV3.esign.signWrongPassword');
  }
  const unusable = `${SIGN_CERTIFICATE_UNUSABLE}: `;
  if (raw.startsWith(unusable)) {
    return t('editorV3.esign.signCertificateUnusable', { reason: raw.slice(unusable.length) });
  }
  return t('editorV3.esign.signFailed', { message: raw });
}

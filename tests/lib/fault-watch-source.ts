// Copyright (c) 2026 Innovation Trigger B.V.
//
// SPDX-License-Identifier: MIT

import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** The page-side fault watch (fault-watch.js) as text, to send into a web view. */
export const FAULT_WATCH_SOURCE = readFileSync(fileURLToPath(new URL('./fault-watch.js', import.meta.url)), 'utf8');

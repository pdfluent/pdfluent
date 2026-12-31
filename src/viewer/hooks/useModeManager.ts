// Copyright (c) 2026 Innovation Trigger B.V.
//
// SPDX-License-Identifier: MIT

import { useState } from 'react';
import type { ViewerMode } from '../types';

export function useModeManager() {
  const [mode, setMode] = useState<ViewerMode>('read');

  return { mode, setMode };
}

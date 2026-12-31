// Copyright (c) 2026 Innovation Trigger B.V.
//
// SPDX-License-Identifier: MIT


// Scene 06: the page organiser, one page selected.

import { scene } from '../lib/scene';
import { DEMO_REPORT } from '../lib/demo';
import { openTool } from '../../journeys/lib/ui';

scene('06-page-organiser', { journey: 'J-73' }, async (c) => {
  await c.start({ open: DEMO_REPORT, as: 'Quarterly-Operations-Report.pdf' });
  await openTool(c, 'Organize pages');
  await c.waitFor('[data-testid="organize-page-tile-2"]');
  await c.s.click('[data-testid="organize-page-tile-1"]');
  await c.shot();
});

'use client';

import { useEffect, useState } from 'react';

/**
 * Whether `on` has held for `ms` without a break: false at once when `on` goes false, true only
 * once it has stayed true for `ms` (polish 2026-11-26, the independent reading A2: a navigation
 * says it is on its way only past a short delay, so a fast one never shows it).
 */
export function useDelayedFlag(on: boolean, ms: number): boolean {
  const [held, setHeld] = useState(false);
  useEffect(() => {
    if (!on) {
      setHeld(false);
      return;
    }
    const timer = window.setTimeout(() => setHeld(true), ms);
    return () => window.clearTimeout(timer);
  }, [on, ms]);
  return on && held;
}

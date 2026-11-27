'use client';

import { useState } from 'react';

/**
 * Whether a page's first reads have answered (polish 2026-11-26, M1 step 4): false while
 * `awaited` holds on the way to the first answer, then true for good, from the first render at
 * which `awaited` is false. A page draws its skeleton or its loading line until then and never
 * again: a later read of the same queries (a tab, a filter, a page of a list, a section that
 * mounts and asks again for a read that failed) says it is loading in its own place, and the page
 * does not fall back to its skeleton, which would unmount the section that asked and start the
 * same read over, for ever.
 *
 * `awaited` must hold from the page's first render (a read enabled from the start, or the read the
 * others wait on): a first render with nothing awaited counts as answered.
 */
export function useAnsweredOnce(awaited: boolean): boolean {
  const [answered, setAnswered] = useState(false);
  if (!answered && !awaited) setAnswered(true);
  return answered || !awaited;
}

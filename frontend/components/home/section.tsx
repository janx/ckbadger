'use client';

import type { ReactNode } from 'react';
import type { ChartBody } from '@/components/home/mini-chart';
import { PromptHeading } from '@/components/ui/prompt-heading';

/** A homepage section heading: unframed, 17 px / 600 (h2.text-section), set lowercase. */
export const SECTION_HEADING_CLASS = 'text-text-bright m-0 text-section';

/**
 * A homepage section heading as a command line (rubbing × Song print, phase 2): the prompt square,
 * then the section's name as the command and, when it has them, its args; a note (phase 5: a
 * link, the block a figure is read at) stands at the row's right end, outside the heading's name.
 */
export function SectionHeading({
  id,
  command,
  args,
  note,
}: {
  id?: string;
  command: ReactNode;
  args?: ReactNode;
  note?: ReactNode;
}) {
  return (
    <PromptHeading
      id={id}
      command={command}
      args={args}
      note={note}
      className={SECTION_HEADING_CLASS}
    />
  );
}

/** A heading row that states the section's one hint at its right (consistency C10). */
export const SECTION_HEAD_CLASS = 'flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1';
export const SECTION_HINT_CLASS = 'text-text-dim text-meta whitespace-nowrap';

/**
 * The Activity section's two heading rows, the feed's and the figures' (rubbing × Song print,
 * phase 5, H4 / H5): one class, so where the columns stand side by side the two command lines sit
 * on one line at one height. The heading, with its note, stretches the row's width (a column
 * flex), so the note stands at the right end.
 */
export const ACTIVITY_HEAD_CLASS = 'flex min-h-11 flex-col justify-center';

/**
 * The page's column tracks: as many as fit at 220 px, 40 px apart (at 1440: 104 / 422 / 740 /
 * 1058). The small multiples stand on them, and from xl the supply's body (polish 2026-11-26, 3.6:
 * its own 7 / 3 grid put its bar's end at 933 and its note at 984): from xl the page's container,
 * 1,232 px, holds four tracks; from lg to xl, 976 px, three (READ-N N4). One definition, a
 * literal for Tailwind in each form.
 */
export const PAGE_COLUMNS = 'grid-cols-[repeat(auto-fit,minmax(220px,1fr))] gap-x-10';
export const PAGE_COLUMNS_XL = 'xl:grid-cols-[repeat(auto-fit,minmax(220px,1fr))] xl:gap-x-10';

/** The small-multiples grid: same-size charts on the page's column tracks. */
export const SMALL_MULTIPLES_CLASS = `grid ${PAGE_COLUMNS} gap-y-8`;

/** What a figure shows: its data is loading, failed, empty, or derived into a view. */
export type Derived<V> =
  | { state: 'loading' }
  | { state: 'error'; message: string }
  | { state: 'empty'; message: string }
  | { state: 'ready'; view: V };

/**
 * Derive a figure's view from its query. A failed fetch and a response that breaks its contract
 * (the derivation throws) both become an explicit error state, never a made-up chart; a response
 * with nothing to draw (`compute` returns null) is the empty state.
 */
export function derive<D, V>(
  query: { data: D | undefined; error: Error | null },
  compute: (data: D) => V | null,
  emptyMessage: string
): Derived<V> {
  if (query.error) return { state: 'error', message: `Failed to load: ${query.error.message}` };
  if (query.data === undefined) return { state: 'loading' };
  try {
    const view = compute(query.data);
    return view === null ? { state: 'empty', message: emptyMessage } : { state: 'ready', view };
  } catch (e) {
    return { state: 'error', message: e instanceof Error ? e.message : String(e) };
  }
}

/** The figure body for a derived view. */
export function bodyOf<V>(d: Derived<V>, chart: (view: V) => ReactNode): ChartBody {
  return d.state === 'ready' ? { state: 'ready', chart: chart(d.view) } : d;
}

/** The view, when there is one (for captions that show a headline). */
export function viewOf<V>(d: Derived<V>): V | null {
  return d.state === 'ready' ? d.view : null;
}

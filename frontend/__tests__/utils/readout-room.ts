import { readingsByShape } from '@/components/ui/units';

/**
 * The readings whose room a readout row keeps (lane C6's fix round, S7): each ghost's words, its
 * pin word ("selected" / "tapped") taken off, a no-break space read as the space it draws.
 */
export function roomOf(readout: Element): string[] {
  return [...readout.querySelectorAll('[data-readout-ghost]')]
    .map((ghost) =>
      [...ghost.querySelectorAll('[data-ghost-text]')]
        .map((g) => g.getAttribute('data-ghost-text'))
        .join('')
        .replace(/^(selected|tapped) /, '')
    )
    .sort();
}

/** The room a row must keep for these readings: one of each shape, as `readingsByShape` keeps. */
export function roomFor(readings: readonly string[]): string[] {
  return (readingsByShape(readings) as string[]).map((r) => r.replace(/ /g, ' ')).sort();
}

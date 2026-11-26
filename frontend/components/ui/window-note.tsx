import { windowWords, type FigureWindow } from '@/lib/figure-window';
import { cn } from '@/lib/utils';

/**
 * A figure's window, printed one way (polish 2026-11-26, 2.1; `lib/figure-window.ts`): under its
 * number, a note in the quiet ink at the meta step, the same in the header strip's vitals and in
 * the home tiles. `window` null is a figure whose window is not known yet (a day's tile before its
 * series answers): the note keeps its line, empty, so nothing moves when the words arrive. `words`
 * stands in for the window's own words while a reader points at another bucket of the figure's
 * series (a tile's readout: that bucket's day or hour).
 */
export function WindowNote({
  window,
  words,
  className,
}: {
  window: FigureWindow | null;
  words?: string;
  className?: string;
}) {
  const text = words ?? (window === null ? null : windowWords(window));
  return (
    <span
      data-window={window === null ? 'pending' : window.kind}
      aria-hidden={text === null ? 'true' : undefined}
      className={cn('text-text-dim text-meta block whitespace-nowrap', className)}
    >
      {text ?? ' '}
    </span>
  );
}

import type { ReactNode } from 'react';
import { cn } from '@/lib/utils';

/**
 * The page's status note: a sentence in the warning ink in a quiet box, on the measure, read out as
 * a status (`role="status"`). The charts' sync note drew it first (`ChartSyncNote`); a page that
 * says its data is not whole (the charts' history, an item this explorer has not read since a
 * block, a protocol's cells it could not read) says it in this one frame. A long id or reason
 * breaks anywhere, so no note widens a 390 px page.
 */
export function StatusNote({
  children,
  spaced = false,
  testId,
}: {
  children: ReactNode;
  /** The chart page's 20 px under the note, above its chart. */
  spaced?: boolean;
  testId?: string;
}) {
  return (
    <p
      role="status"
      data-testid={testId}
      className={cn(
        'text-warning border-warning/30 bg-warning/10 text-small max-w-measure border px-3 py-2 [overflow-wrap:anywhere]',
        spaced && 'mb-5'
      )}
    >
      {children}
    </p>
  );
}

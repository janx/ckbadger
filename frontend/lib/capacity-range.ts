export type CapacityRangeKey = '30d' | '90d' | '1y' | 'all';

/** The script pages' capacity range, in the one spelling of a span (components/ui/range-select.tsx). */
export const CAPACITY_RANGE_OPTIONS: ReadonlyArray<{ key: CapacityRangeKey; label: string }> = [
  { key: '30d', label: '30 d' },
  { key: '90d', label: '90 d' },
  { key: '1y', label: '1 y' },
  { key: 'all', label: 'all' },
];

/**
 * A span of a script's capacity history by its length: the last `days` complete chain days. The
 * API ends it at its last complete day, by the chain's time (lane L7, board 18, ask 4: the page sent
 * `to` = the browser's UTC date, a day not complete for 16 hours of each day, and the history's last
 * point was a partial day beside "last full day"). The page computes no date.
 */
export interface CapacitySpan {
  days: number;
}

const SPAN_DAYS: Record<Exclude<CapacityRangeKey, 'all'>, number> = {
  '30d': 30,
  '90d': 90,
  '1y': 365,
};

export function getCapacityRangeParams(range: CapacityRangeKey): CapacitySpan | undefined {
  return range === 'all' ? undefined : { days: SPAN_DAYS[range] };
}

/**
 * Whether a capacity history's answer opens at a window's edge: the history began before its first
 * answered day, which the route says by `firstDay` (lane L7). A window that opens before the history
 * answers from the history's own first day, and the whole history opens there, so its first day is
 * a beginning only where it is `firstDay`. The route sends `firstDay` with every answer; an answer
 * without it is a whole history (an older route answered no window). A `firstDay` after the first
 * answered day — or none beside an answered day — is refused: the route answers no day before a
 * history began.
 */
export function opensAtWindowEdge(
  chart: { data: readonly { date: string }[]; firstDay?: string | null },
  context: string
): boolean {
  const first = chart.data[0];
  if (!first || chart.firstDay === undefined) return false;
  if (chart.firstDay === null || chart.firstDay > first.date)
    throw new Error(
      `${context}: the history begins on ${chart.firstDay}, after its first answered day ${first.date}`
    );
  return chart.firstDay < first.date;
}

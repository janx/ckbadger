/**
 * The script capacity history route's window contract (lane L7, board 18, ask 4), answered from a
 * recorded whole history as the API answers it (`crates/api/src/routes/scripts.rs`,
 * `resolve_script_chart_days`): the whole history's last day is the last complete day; a span of
 * `days` ends there; `from`/`to` are taken where `to` is not after it, refused (the route's 400)
 * where it is; a window answers the whole history's days inside it, from the history's own first
 * day where the window opens before it, and says where the history began (`firstDay`); its
 * `historyPeak` is the history's first greatest day from its first day through the window's last
 * (code review 2026-12-04, S1: it was `totalPeak`, the window's own).
 */
interface Day {
  date: string;
  values: Record<string, string>;
}
interface WholeHistory {
  data: Day[];
  series: { key: string }[];
  [key: string]: unknown;
}
type Asked = { days: number } | { from?: string; to?: string } | undefined;

const shift = (date: string, days: number) =>
  new Date(Date.parse(`${date}T00:00:00Z`) + days * 86_400_000).toISOString().slice(0, 10);

export function windowOfHistory<T extends WholeHistory>(whole: T, asked: Asked) {
  const last = whole.data[whole.data.length - 1].date;
  const firstDay = whole.data[0].date;
  let from: string | undefined;
  let to = last;
  if (asked && 'days' in asked) {
    if (Object.keys(asked).length !== 1)
      throw new Error('400: days names a window alone: ask for days, or for from/to, not both');
    from = shift(last, -(asked.days - 1));
  } else if (asked) {
    for (const [which, date] of [
      ['to', asked.to],
      ['from', asked.from],
    ] as const)
      if (date !== undefined && date > last)
        throw new Error(
          `400: ${which} ${date} is after the last complete chain day ${last}: a day not complete has no daily value`
        );
    from = asked.from;
    to = asked.to ?? last;
  }
  const data = whole.data.filter(
    (day) => (from === undefined || day.date >= from) && day.date <= to
  );
  const held = (day: Day) =>
    whole.series.reduce((sum, series) => sum + BigInt(day.values[series.key]), BigInt(0));
  const peak = whole.data
    .filter((day) => day.date <= to)
    .reduce<Day | null>((best, day) => (!best || held(day) > held(best) ? day : best), null);
  return {
    ...whole,
    data,
    firstDay: data.length ? firstDay : null,
    historyPeak: peak ? { date: peak.date, value: held(peak).toString() } : null,
  };
}

/** A mock of `api.getScriptCapacityChart` answering by the contract from a whole history. */
export const capacityHistoryByContract =
  <T extends WholeHistory>(whole: T) =>
  async (_name: string, asked?: Asked) =>
    windowOfHistory(whole, asked) as never;

/**
 * What a series did, read from its own exact points (polish 2026-11-26, finding 3.4): the one
 * function a history's sentence reads its shape from. The sentence over the .bit collection's
 * history said "rose from 10,999 CKB … to 1,285,414 CKB" of a series that rose to 48M and fell
 * 97 %: it named the ends and called their order the series' verb. A series' shape is its turns:
 * its first day; its greatest value where that is above both ends (a peak) and its least where
 * that is under both (a trough), each at the first day it was reached, in the order they came; its
 * last day. The sentence walks them with a verb a step ("rose to … then fell to …").
 *
 * Every comparison is exact (BigInt): a figure cut for display never decides a verb.
 */
export interface ShapeDay {
  date: string;
  value: bigint;
}

export type SeriesShape =
  /** One day so far. */
  | { kind: 'one'; day: ShapeDay }
  /** One value every day, since the first. */
  | { kind: 'flat'; value: bigint; since: string }
  /**
   * The series moved: its turns in the order they came, the first day and the last at the ends;
   * `since`, the day its last value began where it has held it more than one day.
   */
  | { kind: 'moved'; turns: ShapeDay[]; since: string | null };

export function seriesShape(days: readonly ShapeDay[]): SeriesShape {
  if (days.length === 0) throw new Error('a series of no days has no shape');
  const first = days[0];
  const last = days[days.length - 1];
  if (days.length === 1) return { kind: 'one', day: first };
  // the first day of the last run of one value
  let start = days.length - 1;
  while (start > 0 && days[start - 1].value === last.value) start--;
  if (start === 0) return { kind: 'flat', value: last.value, since: first.date };
  let peak = 0;
  let trough = 0;
  days.forEach((d, i) => {
    if (d.value > days[peak].value) peak = i;
    if (d.value < days[trough].value) trough = i;
  });
  const ends = [first.value, last.value];
  const turns = [
    ...(ends.every((v) => days[peak].value > v) ? [peak] : []),
    ...(ends.every((v) => days[trough].value < v) ? [trough] : []),
  ]
    .sort((a, b) => a - b)
    .map((i) => days[i]);
  return {
    kind: 'moved',
    turns: [first, ...turns, last],
    since: start < days.length - 1 ? days[start].date : null,
  };
}

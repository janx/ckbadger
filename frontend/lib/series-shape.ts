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
 *
 * What a sentence can say of the turns is what its figures show (lane A7, board 16, ask 7 (1): the
 * M-NFT family's sentence said "fell from 2,679 CKB on 2021-05-06 to 2,679 CKB on 2021-05-14", a
 * trough 0.00008982 CKB under its first day, true of the data and false of the words). So the shape
 * takes the print its sentence writes each figure in (`printed`), and a peak or a trough is said
 * only where its figure prints apart from the turns said beside it; the ends are always said. The
 * print decides which turns are SAID, never a verb: a verb is still the order of two exact values,
 * and as a print that cuts is monotonic (a larger value never prints smaller), two turns whose
 * figures print apart are in the order of their values. A series that moved but whose every day
 * prints as one figure has no move a figure can show: it is `alike`. So too the day its last value
 * began is said only where that day's change prints apart (lane A7b, board 18, ask 3).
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
   * The series moved: the turns its figures can say, in the order they came, the first day and the
   * last at the ends, each figure printed apart from the turn before it; `since`, the day its last
   * value began where it has held it more than one day and that day's change prints apart (the
   * figure printed for the day before differs from its own).
   */
  | { kind: 'moved'; turns: ShapeDay[]; since: string | null }
  /**
   * The series moved, and every day of it prints as one figure: its first day and its last (their
   * values differ, their figures do not). No day of it begins a value its figure can show, so it
   * has no `since`.
   */
  | { kind: 'alike'; first: ShapeDay; last: ShapeDay };

export function seriesShape(
  days: readonly ShapeDay[],
  /** A figure as its sentence prints it: a cut of the value (monotonic), never a rounding. */
  printed: (value: bigint) => string
): SeriesShape {
  if (days.length === 0) throw new Error('a series of no days has no shape');
  const first = days[0];
  const last = days[days.length - 1];
  if (days.length === 1) return { kind: 'one', day: first };
  // the first day of the last run of one value
  let start = days.length - 1;
  while (start > 0 && days[start - 1].value === last.value) start--;
  if (start === 0) return { kind: 'flat', value: last.value, since: first.date };
  // The day the last value began is said where that value has held more than one day and where
  // that day's change prints apart: the figure printed for the day before and the figure printed
  // for that day differ (lane A7b, board 18, ask 3). Where they print alike no figure shows the
  // change, and a reader dates the last figure by it ("rose from 8,040 CKB on 2022-03-18 to 20,101
  // CKB; unchanged since 2024-12-20" of a figure first printed on 2022-08-21, the change that day
  // 0.00001423 CKB): no day is said, and none in its place.
  const since =
    start < days.length - 1 && printed(days[start - 1].value) !== printed(days[start].value)
      ? days[start].date
      : null;
  let peak = 0;
  let trough = 0;
  days.forEach((d, i) => {
    if (d.value > days[peak].value) peak = i;
    if (d.value < days[trough].value) trough = i;
  });
  const ends = [first.value, last.value];
  const between = [
    ...(ends.every((v) => days[peak].value > v) ? [peak] : []),
    ...(ends.every((v) => days[trough].value < v) ? [trough] : []),
  ]
    .sort((a, b) => a - b)
    .map((i) => days[i]);
  // A peak or a trough is said where its figure prints apart from the turns beside it. A turn left
  // unsaid printed as a neighbour, so the turns said still print apart one from the next: a peak
  // and a trough that both stay print apart from each other, and one that stays beside an unsaid
  // one prints apart from it, which printed as the end beyond it.
  const turns = [first, ...between, last];
  const said = turns.filter(
    (turn, i) =>
      i === 0 ||
      i === turns.length - 1 ||
      (printed(turn.value) !== printed(turns[i - 1].value) &&
        printed(turn.value) !== printed(turns[i + 1].value))
  );
  // Only the two ends can then print alike, and they do only where every day does (a print that
  // cuts is monotonic: a peak or a trough printed apart from them would have been said, and with
  // none every value lies between the ends).
  if (said.length === 2 && printed(first.value) === printed(last.value))
    return { kind: 'alike', first, last };
  return { kind: 'moved', turns: said, since };
}

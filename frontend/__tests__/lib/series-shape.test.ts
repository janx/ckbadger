import { describe, expect, it } from 'vitest';
import { seriesShape, type ShapeDay } from '@/lib/series-shape';
import { ckbAmountText } from '@/lib/amount-form';
import hands from '@/__tests__/fixtures/objects/hands-of-community-history.json';
import mnft from '@/__tests__/fixtures/scripts/mnft-family-history.json';

/**
 * Polish 2026-11-26, finding 3.4: one function reads a series' shape for the sentence over a
 * history. The .bit collection's sentence said "rose from 10,999 CKB … to 1,285,414 CKB" of a
 * series that rose to 48M and fell 97 %: the verb was the ends', the shape the turns'.
 */

const day = (date: string, value: number | bigint): ShapeDay => ({ date, value: BigInt(value) });
/**
 * A print that tells every value apart (the value written whole): the shape of the exact series,
 * every turn said (lane A7: the shape takes the print its sentence writes each figure in).
 */
const whole = (value: bigint) => value.toString();
/** The turns of a series that moved. */
const turns = (days: readonly ShapeDay[]) => {
  const shape = seriesShape(days, whole);
  if (shape.kind !== 'moved') throw new Error(`a ${shape.kind} series has no turns`);
  return shape.turns;
};

describe('a series’ shape, from its own exact points', () => {
  it('is one day where it has one', () => {
    expect(seriesShape([day('2025-01-07', 215)], whole)).toEqual({
      kind: 'one',
      day: day('2025-01-07', 215),
    });
  });

  it('is flat, since its first day, where every day holds one value', () => {
    expect(seriesShape([day('2025-01-07', 9), day('2025-01-08', 9)], whole)).toEqual({
      kind: 'flat',
      value: BigInt(9),
      since: '2025-01-07',
    });
  });

  it('turns at a peak above both its ends: rose to it, then fell', () => {
    // the .bit collection: from 10,999 to a peak of 48M, then down to 1.29M
    expect(
      seriesShape(
        [
          day('2021-10-25', 10_999),
          day('2023-03-01', 48_000_000),
          day('2024-06-01', 3_000_000),
          day('2026-11-16', 1_285_414),
        ],
        whole
      )
    ).toEqual({
      kind: 'moved',
      turns: [
        day('2021-10-25', 10_999),
        day('2023-03-01', 48_000_000),
        day('2026-11-16', 1_285_414),
      ],
      since: null,
    });
  });

  it('turns at a trough under both its ends: fell to it, then rose', () => {
    expect(turns([day('2024-01-01', 500), day('2024-01-02', 10), day('2024-01-03', 300)])).toEqual([
      day('2024-01-01', 500),
      day('2024-01-02', 10),
      day('2024-01-03', 300),
    ]);
  });

  it('turns at both, in the order they came', () => {
    expect(
      turns([
        day('2024-01-01', 100),
        day('2024-01-02', 900),
        day('2024-01-03', 5),
        day('2024-01-04', 300),
      ])
    ).toEqual([
      day('2024-01-01', 100),
      day('2024-01-02', 900),
      day('2024-01-03', 5),
      day('2024-01-04', 300),
    ]);
  });

  it('has no turn where its ends are its greatest and least, and names the day its last value began', () => {
    expect(
      seriesShape(
        [
          day('2024-01-01', 100),
          day('2024-01-02', 200),
          day('2024-01-03', 300),
          day('2024-01-04', 300),
        ],
        whole
      )
    ).toEqual({
      kind: 'moved',
      turns: [day('2024-01-01', 100), day('2024-01-04', 300)],
      since: '2024-01-03',
    });
  });

  it('turns at the first day of a peak held for days', () => {
    expect(
      turns([
        day('2024-01-01', 100),
        day('2024-01-02', 500),
        day('2024-01-03', 500),
        day('2024-01-04', 200),
      ])
    ).toEqual([day('2024-01-01', 100), day('2024-01-02', 500), day('2024-01-04', 200)]);
  });

  it('compares the exact values, not a cut figure', () => {
    expect(
      seriesShape(
        [
          { date: '2024-01-01', value: BigInt('100000000001') },
          { date: '2024-01-02', value: BigInt('100000000000') },
        ],
        whole
      ).kind
    ).toBe('moved');
  });

  it('refuses an empty series', () => {
    expect(() => seriesShape([], whole)).toThrow(/no days/);
  });
});

/**
 * Lane A7 (board 16, ask 7 (1)): the M-NFT family's sentence said "fell from 2,679 CKB on
 * 2021-05-06 to 2,679 CKB on 2021-05-14": its trough, 0.00008982 CKB under its first day, is a
 * true turn of the exact series, and its figure prints as the first day's. A turn is said only
 * where its figure prints apart from the turns said beside it; every verb is still the exact
 * values' (a print that cuts is monotonic, so two figures that print apart are in the order of
 * their values).
 */
describe('the turns a sentence can say: only where their printed figures differ', () => {
  /** The page's print of a CKB figure in prose: the summary form, cut (R5). */
  const summary = (shannons: bigint) => ckbAmountText(shannons, 'summary');
  const shannons = (date: string, value: string): ShapeDay => ({ date, value: BigInt(value) });

  it('does not say a dip at the first end that prints as the first day (the M-NFT family)', () => {
    // the M-NFT family's first nine days and its peak and last day, as :8193 sent them
    const first = shannons('2021-05-06', '267999995509');
    const peak = shannons('2023-04-21', '629441861608491');
    const last = shannons('2026-11-30', '616838942283254');
    expect(
      seriesShape(
        [
          first,
          shannons('2021-05-07', '267999992515'),
          shannons('2021-05-12', '267999989521'),
          shannons('2021-05-14', '267999986527'),
          shannons('2021-05-15', '1487399949102'),
          peak,
          last,
        ],
        summary
      )
    ).toEqual({ kind: 'moved', turns: [first, peak, last], since: null });
  });

  it('does not say a bump at the first end that prints as the first day', () => {
    // 1,000.5 → 1,000.9 → 400: the peak prints "1,000" as the first day does
    const first = shannons('2024-01-01', '100050000000');
    const last = shannons('2024-01-03', '40000000000');
    expect(seriesShape([first, shannons('2024-01-02', '100090000000'), last], summary)).toEqual({
      kind: 'moved',
      turns: [first, last],
      since: null,
    });
  });

  it('does not say a dip at the last end that prints as the last day', () => {
    // 5,000 → 2,000.3 → 2,000.7: the trough prints "2,000" as the last day does
    const first = shannons('2024-01-01', '500000000000');
    const last = shannons('2024-01-03', '200070000000');
    expect(seriesShape([first, shannons('2024-01-02', '200030000000'), last], summary)).toEqual({
      kind: 'moved',
      turns: [first, last],
      since: null,
    });
  });

  it('does not say a bump at the last end that prints as the last day', () => {
    // 100 → 3,000.9 → 3,000.2 (held two days): the peak prints "3,000" as the last day does
    const first = shannons('2024-01-01', '10000000000');
    const last = shannons('2024-01-04', '300020000000');
    expect(
      seriesShape(
        [
          first,
          shannons('2024-01-02', '300090000000'),
          shannons('2024-01-03', '300020000000'),
          last,
        ],
        summary
      )
      // re-pinned on purpose (lane A7b, board 18, ask 3): the change on 2024-01-03, 3,000.9 to
      // 3,000.2, prints "3,000" on both days, so no day is named (it was `since: '2024-01-03'`)
    ).toEqual({ kind: 'moved', turns: [first, last], since: null });
  });

  it('keeps a turn that prints apart from both its neighbours, beside one that does not', () => {
    // 100.004 → 100.009 (a peak that prints as the first day) → 5 (a trough apart) → 50
    const first = shannons('2024-01-01', '10000400000');
    const trough = shannons('2024-01-03', '500000000');
    const last = shannons('2024-01-04', '5000000000');
    expect(
      seriesShape([first, shannons('2024-01-02', '10000900000'), trough, last], summary)
    ).toEqual({ kind: 'moved', turns: [first, trough, last], since: null });
  });

  it('says every turn whose figures print apart, as before', () => {
    const days = [
      shannons('2024-01-01', '10000000000'),
      shannons('2024-01-02', '90000000000'),
      shannons('2024-01-03', '500000000'),
      shannons('2024-01-04', '30000000000'),
    ];
    expect(seriesShape(days, summary)).toEqual({ kind: 'moved', turns: days, since: null });
  });

  it('is alike, not flat and not moved, where every figure prints the same and the values differ', () => {
    // the M-NFT family's first nine days: 2,679.99995509 down to 2,679.99986527, all "2,679"
    const first = shannons('2021-05-06', '267999995509');
    const last = shannons('2021-05-14', '267999986527');
    expect(
      seriesShape(
        [
          first,
          shannons('2021-05-07', '267999992515'),
          shannons('2021-05-11', '267999992515'),
          shannons('2021-05-12', '267999989521'),
          shannons('2021-05-13', '267999989521'),
          last,
        ],
        summary
      )
    ).toEqual({ kind: 'alike', first, last });
  });

  it('is alike where a peak and the ends all print the same', () => {
    const first = shannons('2024-01-01', '100010000000');
    expect(
      seriesShape(
        [
          first,
          shannons('2024-01-02', '100090000000'),
          shannons('2024-01-03', '100050000000'),
          shannons('2024-01-04', '100050000000'),
        ],
        summary
      )
    ).toEqual({ kind: 'alike', first, last: shannons('2024-01-04', '100050000000') });
  });

  it('is still flat where every value is the same', () => {
    expect(
      seriesShape(
        [shannons('2024-01-01', '267999995509'), shannons('2024-01-02', '267999995509')],
        summary
      )
    ).toEqual({ kind: 'flat', value: BigInt('267999995509'), since: '2024-01-01' });
  });
});

/**
 * Lane A7b (board 18, ask 3; the owner's word of 2026-12-01, "只有那一天的变化从数字上看得出来时才写
 * “unchanged since”；看不出来就不写日期。不加新词。"): the Hands of Community class said "rose from
 * 8,040 CKB on 2022-03-18 to 20,101 CKB; unchanged since 2024-12-20". 20,101 first printed on
 * 2022-08-21; the change on 2024-12-20 was a fall of 0.00001423 CKB, "20,101" on both days, and a
 * reader dates the rise by it. The day the last value began is said only where that day's change
 * prints apart: the figure printed for the day before and the figure printed for that day differ,
 * by the sentence's own print. Where they print alike no day is said, and no other in its place.
 */
describe('the day a sentence says its last value began: only where that day’s change prints apart', () => {
  /** The page's print of a CKB figure in prose: the summary form, cut (R5). */
  const summary = (shannons: bigint) => ckbAmountText(shannons, 'summary');
  /** A recorded series' days, each day's whole as the route states it. */
  const recorded = (data: readonly { date: string; values: { capacity: string } }[]) =>
    data.map((d) => day(d.date, BigInt(d.values.capacity)));

  it('names no day whose change prints alike (the Hands of Community class, as recorded)', () => {
    const days = recorded(hands.history.data);
    const at = days.findIndex((d) => d.date === '2024-12-20');
    // the recorded change on that day: 20,101.99329373 → 20,101.9932795, both "20,101"
    expect(days[at - 1].value).toBe(BigInt('2010199329373'));
    expect(days[at].value).toBe(BigInt('2010199327950'));
    expect(days.slice(at).every((d) => d.value === days[at].value)).toBe(true);
    expect(summary(days[at - 1].value)).toBe(summary(days[at].value));
    expect(seriesShape(days, summary)).toEqual({
      kind: 'moved',
      turns: [day('2022-03-18', BigInt('804000000000')), days[days.length - 1]],
      since: null,
    });
  });

  it('names the day where its change prints apart (the M-NFT family, as recorded)', () => {
    const days = recorded(mnft.chart.data);
    const at = days.findIndex((d) => d.date === '2025-09-15');
    // 6,168,276 CKB on 2025-09-14, 6,168,389 CKB from 2025-09-15
    expect(summary(days[at - 1].value)).toBe('6,168,276');
    expect(summary(days[at].value)).toBe('6,168,389');
    const shape = seriesShape(days, summary);
    expect(shape.kind === 'moved' && shape.since).toBe('2025-09-15');
  });

  /**
   * Every series of two to five days over each alphabet: values a hair apart across each band of
   * the summary print (a step of 1 CKB from 1,000 up, 0.01 from 1, a shannon under 1), the ask's
   * own figures among them.
   */
  const ALPHABETS: readonly (readonly string[])[] = [
    // "1,999", "2,000", "2,000", "2,000", "2,001"
    ['199999999999', '200000000000', '200000001423', '200099999999', '200100000000'],
    // "0.99999999", "1", "1", "1", "1.01"
    ['99999999', '100000000', '100000001', '100999999', '101000000'],
    // the class: "8,040", then "20,101" three times, "20,102"
    ['804000000000', '2010199327950', '2010199329373', '2010199785519', '2010200000000'],
    // "0", "0.00000001", "1", "1,000", "1,000"
    ['0', '1', '100000000', '100000000000', '100000000001'],
  ];
  function* series(alphabet: readonly string[]): Generator<ShapeDay[]> {
    for (let length = 2; length <= 5; length++)
      for (let n = 0; n < alphabet.length ** length; n++) {
        const days: ShapeDay[] = [];
        for (let i = 0, rest = n; i < length; i++, rest = Math.floor(rest / alphabet.length))
          days.push(day(`2024-01-0${i + 1}`, BigInt(alphabet[rest % alphabet.length])));
        yield days;
      }
  }

  it('names the day exactly where the figures of that day and the day before differ', () => {
    let named = 0;
    let unnamed = 0;
    for (const alphabet of ALPHABETS)
      for (const days of series(alphabet)) {
        const shape = seriesShape(days, summary);
        // the first day of the last run of one exact value
        let start = days.length - 1;
        while (start > 0 && days[start - 1].value === days[days.length - 1].value) start--;
        if (shape.kind !== 'moved') continue;
        const held = start < days.length - 1;
        const apart = summary(days[start - 1].value) !== summary(days[start].value);
        expect(shape.since, days.map((d) => d.value).join(' → ')).toBe(
          held && apart ? days[start].date : null
        );
        if (held && apart) named++;
        if (held && !apart) unnamed++;
      }
    // both sides of the rule are met, many times over
    expect(named).toBeGreaterThan(100);
    expect(unnamed).toBeGreaterThan(100);
  });

  it('names the day its last value began wherever every value prints apart, as before', () => {
    for (const alphabet of ALPHABETS)
      for (const days of series(alphabet)) {
        const shape = seriesShape(days, whole);
        if (shape.kind !== 'moved') continue;
        let start = days.length - 1;
        while (start > 0 && days[start - 1].value === days[days.length - 1].value) start--;
        expect(shape.since).toBe(start < days.length - 1 ? days[start].date : null);
      }
  });
});

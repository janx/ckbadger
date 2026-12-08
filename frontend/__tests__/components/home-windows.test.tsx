// Re-pinned on purpose (polish lane L, 6.2): a day without its year keeps the date's separator,
// "11-26" (lib/daily-series.ts dayLabel; it was "11/26").
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { VitalsStrip } from '@/components/stats-bar';
import { NetworkSection } from '@/components/home/network-section';
import { CkbytesSection } from '@/components/home/ckbytes-section';
import { ActivityStats } from '@/components/home/activity-stats';
import { PAGE_COLUMNS } from '@/components/home/section';
import { gapPx, textRunPx } from '@/__tests__/utils/tailwind-box';

/**
 * Polish 2026-11-26, finding 2.1: on the home page one quantity had two answers side by side, and
 * only dim small print, or nothing, said why — the header strip's `Block time 11.52 s` over the
 * tile's `9.59 s`, `Hash rate` likewise, `DAO deposits · daily change +9,849,621` beside a red
 * `Change in 24 h −4,732,385 CKB`, `Activities 6,404` over `Daily activity 6,525`.
 *
 * Over the strip and the three sections, with the fixtures' data: every figure that states a
 * number states its window; a quantity stated twice is stated over two named windows that differ;
 * and of the two pairs that read with opposite signs or one under the other, one each stays (the
 * full day, as the charts beside them draw full days).
 */
describe('the home page: a quantity twice is two named windows', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  async function renderHome() {
    render(
      <>
        <VitalsStrip />
        <NetworkSection />
        <CkbytesSection />
        <ActivityStats />
      </>
    );
    // every figure answered: no window waits for its series
    await waitFor(() => {
      expect(document.querySelectorAll('[data-vital]').length).toBe(5);
      expect(document.querySelectorAll('figure [data-window="pending"]')).toHaveLength(0);
      expect(screen.getByTestId('home-dao-deposited')).toBeInTheDocument();
      expect(screen.getByTestId('home-activity-types')).toBeInTheDocument();
    });
  }

  /**
   * Every stated figure: its name and the window under its number. The epoch is no figure over a
   * window: it is the tip's place, which its own words state (`246 / 1,590 ≈ 3h 8m left`).
   */
  function figures() {
    // a vital states its window in words, the group's description (the lead's ruling: the strip
    // draws no second line); a tile prints it under its headline
    const vitals = [
      ...document.querySelectorAll<HTMLElement>('[data-vital]:not([data-vital="Epoch"])'),
    ].map((v) => {
      const described = v.getAttribute('aria-describedby');
      return {
        name: v.getAttribute('data-vital')!,
        window: described ? document.getElementById(described)!.textContent : null,
        printed: v.querySelector('[data-window]') !== null,
      };
    });
    const tiles = [...document.querySelectorAll<HTMLElement>('figure')]
      .filter((f) => f.querySelector('figcaption'))
      .map((f) => ({
        // a home tile's title is its link to the full chart
        name: f.querySelector('figcaption a')!.textContent!,
        window: f.querySelector('[data-window]')?.textContent ?? null,
        printed: f.querySelector('[data-window]') !== null,
      }));
    return [...vitals, ...tiles];
  }

  it('states every figure’s window', async () => {
    await renderHome();
    const all = figures();
    expect(all.map((f) => f.name)).toEqual([
      'Tip',
      'Block time',
      'Hash rate',
      'Difficulty',
      'Block time',
      'Hash rate',
      'Uncle rate',
      'Transactions',
      'Knowledge size',
      'DAO deposits',
      'Daily activity',
    ]);
    for (const f of all) expect(f.window?.trim(), f.name).toBeTruthy();
  });

  it('names two different windows wherever a quantity is stated twice', async () => {
    await renderHome();
    const byName = new Map<string, string[]>();
    for (const f of figures()) byName.set(f.name, [...(byName.get(f.name) ?? []), f.window!]);
    const twice = [...byName].filter(([, windows]) => windows.length > 1);
    expect(twice.map(([name]) => name)).toEqual(['Block time', 'Hash rate']);
    for (const [name, windows] of twice) {
      expect(new Set(windows).size, name).toBe(windows.length);
      // the strip's recent blocks, the tile's last full day by its date
      expect(windows[0], name).toBe('over the last 600 blocks');
      expect(windows[1], name).toMatch(/^\d{2}-\d{2}$/);
    }
  });

  it('prints the window where the second answer stands, the tile, and keeps the strip one line', async () => {
    await renderHome();
    const all = figures();
    // the tiles print theirs; the strip's vitals state theirs in words only
    for (const f of all.slice(4)) expect(f.printed, f.name).toBe(true);
    for (const f of all.slice(0, 4)) expect(f.printed, f.name).toBe(false);
    expect(screen.getByTestId('home-block-time').querySelector('[data-window]')).toHaveTextContent(
      /^\d{2}-\d{2}$/
    );
    expect(screen.getByTestId('home-hash-rate').querySelector('[data-window]')).toHaveTextContent(
      /^\d{2}-\d{2}$/
    );
  });

  it('keeps one of each pair that read against each other: the full day', async () => {
    await renderHome();
    // the DAO deposits' change: the tile's last full day, never the block's rolling 24 h
    const dao = screen.getByTestId('home-dao');
    expect(dao).not.toHaveTextContent(/Change in 24 h/);
    expect(screen.queryByTestId('home-dao-change-24h')).toBeNull();
    // the activities: the daily figure's last full day, never a 24 h KPI over it
    const activity = screen.getByTestId('home-activity-stats');
    expect([...activity.querySelectorAll('dt')].map((t) => t.textContent)).toEqual([
      'Addresses',
      'CKB moved',
    ]);
    expect(screen.getByTestId('home-daily-activity-headline').textContent).toMatch(/^[\d,]+$/);
  });
});

/**
 * A tile's caption is two lines (ChartFigure): the title and the head figure, then the sub-label and
 * the window note, each line on its own room. Measured on the running build (ecb0a4c8): the caption
 * was two columns, so the sub-label had the room the head figure left, and a wide head figure folded
 * it (Hash rate's "102.25 PH/s" at a 226.5 px tile, DAO deposits' "+11,361,700" at 278, a read day's
 * exact change everywhere). The second line stands on the tile's whole width now; it must hold in the
 * narrowest tile the page's column tracks make, for every tile and every bucket it reads, where the
 * window note is the bucket's own words ("11:00 · in progress"). This is the budget the line relies
 * on; the words fitted before the caption was two lines too.
 */
describe('the home tiles: the caption’s second line holds in the narrowest tile', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('holds the sub-label, the line’s gap and the window note in the narrowest track, at rest and read', async () => {
    const track = /minmax\((\d+)px,/.exec(PAGE_COLUMNS);
    if (track === null) throw new Error(`no track's least width in PAGE_COLUMNS "${PAGE_COLUMNS}"`);
    const narrowest = Number(track[1]);
    render(
      <>
        <NetworkSection />
        <CkbytesSection />
        <ActivityStats />
      </>
    );
    const tiles = () =>
      [...document.querySelectorAll<HTMLElement>('figure')].filter(
        (f) => f.querySelector('figcaption') && f.querySelector('svg[role="img"]')
      );
    await waitFor(() => expect(tiles()).toHaveLength(7));
    expect(tiles().map((f) => f.querySelector('figcaption a')!.textContent)).toEqual([
      'Block time',
      'Hash rate',
      'Uncle rate',
      'Transactions',
      'Knowledge size',
      'DAO deposits',
      'Daily activity',
    ]);
    for (const fig of tiles()) {
      const name = fig.querySelector('figcaption a')!.textContent!;
      const testId = fig.getAttribute('data-testid')!;
      // the line as its classes draw it (tailwind-box): the sub-label's run at its step (small,
      // 13 px), the line's gap (gap-2, 8 px), the window note's run at its step (meta, 12 px)
      const fits = (when: string) => {
        const sub = screen.getByTestId(`${testId}-subtitle`);
        const note = fig.querySelector('[data-window]')!;
        const line = sub.parentElement!;
        expect(line, `${name}: the window note stands on the sub-label's line`).toContainElement(
          note as HTMLElement
        );
        const gap = gapPx(line, narrowest);
        const px =
          textRunPx(sub.textContent!, sub, narrowest) +
          gap +
          textRunPx(note.textContent!, note, narrowest);
        expect(
          px,
          `${name} ${when}: "${sub.textContent}" + ${gap} + "${note.textContent}" is ${px} px in a ${narrowest} px tile`
        ).toBeLessThanOrEqual(narrowest);
      };
      // a range (Transactions: 24 h, 14 d) reads its own buckets: every one of each
      const ranges = within(fig).queryAllByRole('radio');
      for (const range of ranges.length > 0 ? ranges : [null]) {
        if (range !== null) fireEvent.click(range);
        const label = range === null ? '' : ` (${range.textContent})`;
        fits(`at rest${label}`);
        const svg = within(fig).getByRole('img');
        const reading = () => screen.getByTestId(`${testId}-readout`).textContent!;
        // a keyboard focus reads the last bucket, ← the one before, until the first holds
        fireEvent.focus(svg);
        const read: string[] = [];
        while (read[read.length - 1] !== reading()) {
          if (read.length > 200) throw new Error(`${name}: ← never reached a first bucket`);
          read.push(reading());
          fits(`reading ${reading()}${label}`);
          fireEvent.keyDown(svg, { key: 'ArrowLeft' });
        }
        expect(read.length, `${name}${label}`).toBeGreaterThan(1);
        fireEvent.blur(svg);
      }
    }
  });
});

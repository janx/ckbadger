// Re-pinned on purpose (polish lane L, 6.2): a day without its year keeps the date's separator,
// "11-26" (lib/daily-series.ts dayLabel; it was "11/26").
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { VitalsStrip } from '@/components/stats-bar';
import { NetworkSection } from '@/components/home/network-section';
import { CkbytesSection } from '@/components/home/ckbytes-section';
import { ActivityStats } from '@/components/home/activity-stats';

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

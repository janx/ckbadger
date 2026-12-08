// Re-pinned on purpose (polish lane L, 6.2): a day without its year keeps the date's separator,
// "11-26" (lib/daily-series.ts dayLabel; it was "11/26").
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import userEvent from '@testing-library/user-event';
import { fireEvent, render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { server } from '@/__tests__/msw/server';
import { averageBlockTimeChart, txStats, uncleRateChart } from '@/__tests__/msw/fixtures/home';
import { NetworkSection } from '@/components/home/network-section';
import { sectionsWithManyHints } from '@/__tests__/utils/hints';

const API = '/api/:network/v1';

function figure(testId: string) {
  return screen.getByTestId(testId);
}

/** A figure's window note, under its headline (polish 2026-11-26, 2.1: `WindowNote`). */
function windowOf(testId: string) {
  return figure(testId).querySelector('[data-window]') as HTMLElement;
}

describe('NetworkSection', () => {
  beforeEach(() => {
    stubChartWidth(280);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('draws block time, hash rate, uncle rate and transactions as same-size small multiples', async () => {
    render(<NetworkSection />);
    expect(screen.getByRole('heading', { level: 2, name: 'network' })).toBeInTheDocument();

    await waitFor(() =>
      expect(screen.getByTestId('home-block-time-headline')).toHaveTextContent('9.57')
    );
    // the readability plan's P3: each card's unit beside its value and its window named, so the
    // day's 9.57 s is not read against the status strip's recent blocks (it was "9.57" under
    // "daily average, s")
    expect(screen.getByTestId('home-block-time-headline')).toHaveTextContent(/^9\.57 s$/);
    // re-pinned (polish 2026-11-26, 2.1): the sub-label says what the figure is, the window stands
    // under the headline, the day by its date, as the strip's vitals print theirs
    expect(screen.getByTestId('home-block-time-subtitle')).toHaveTextContent(/^daily average$/);
    expect(windowOf('home-block-time')).toHaveTextContent(/^10-23$/);
    expect(windowOf('home-block-time')).toHaveAttribute('data-window', 'day');
    const blockTime = within(figure('home-block-time')).getByRole('img');
    expect(blockTime).toHaveAccessibleName(
      'Average block time per day, 10-10 to 10-23, between 8.66 and 11.10 seconds, 9.57 s on 10-23'
    );
    // Round ticks, not min..max thirds.
    expect(
      [...blockTime.querySelectorAll('[data-axis="y"] text')].map((t) => t.textContent)
    ).toEqual(['8', '9', '10', '11', '12']);
    expect(screen.getByRole('link', { name: 'Block time' })).toHaveAttribute(
      'href',
      '/mainnet/charts/average-block-time'
    );
  });

  // Polish 2026-11-26, finding 3.6: three tiles had a 110 px chart with a y axis; Transactions had
  // a line of block characters with nothing above it and its range switch on the number's line.
  // Now the four are one family: the same head (title, sub-label, number, window), a chart of the
  // same height with its y axis, and the switch at the right end of the readout line under it.
  it('draws the four as one family: one head, one number line, a chart with its y axis (3.6)', async () => {
    render(<NetworkSection />);
    await waitFor(() =>
      expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('731')
    );
    await waitFor(() =>
      expect(screen.getByTestId('home-block-time-headline')).toHaveTextContent('9.57')
    );
    const ids = ['home-block-time', 'home-hash-rate', 'home-uncle-rate', 'home-transactions'];
    for (const id of ids) {
      const fig = figure(id);
      const svg = within(fig).getByRole('img');
      expect(svg.getAttribute('height'), id).toBe(
        within(figure('home-block-time')).getByRole('img').getAttribute('height')
      );
      expect(svg.querySelectorAll('[data-axis="y"] text').length, id).toBeGreaterThanOrEqual(3);
      // the head holds no control: its number stands at the head's right end in every tile.
      // Re-pinned on purpose (the caption is two lines): the number ends the first line, the
      // title's (it was the only child of the caption's right column)
      const caption = fig.querySelector('figcaption')!;
      expect(within(caption).queryByRole('radiogroup'), id).toBeNull();
      expect(caption.firstElementChild!.lastElementChild, id).toBe(
        screen.getByTestId(`${id}-headline`)
      );
    }
    // the range is a control of the chart, at the right of its readout line: beside the live
    // region on its rule, not in it (re-pinned on purpose, READ-N N11)
    const row = screen.getByRole('status', { name: 'Transactions readout' });
    const range = screen.getByRole('radiogroup', { name: 'Transactions range' });
    expect(row).not.toContainElement(range);
    expect(row.parentElement).toContainElement(range);
    // its hours are bars from zero on a y axis that names its scale, as the page's daily activity
    const svg = within(figure('home-transactions')).getByRole('img');
    const bars = [...svg.querySelectorAll('[data-bar]')];
    expect(bars).toHaveLength(24);
    for (const bar of bars) expect(bar.tagName).toBe('rect');
    expect([...svg.querySelectorAll('[data-axis="y"] text')][0]).toHaveTextContent(/^0$/);
  });

  it('keeps the range switch where it is when a range is empty, so the other can be chosen', async () => {
    const user = userEvent.setup();
    server.use(
      http.get(`${API}/statistics/tx-stats`, () =>
        HttpResponse.json({ ...txStats, hourlyData: [] })
      )
    );
    render(<NetworkSection />);
    const fig = figure('home-transactions');
    expect(await within(fig).findByText('No transactions.')).toBeInTheDocument();
    await user.click(within(fig).getByRole('radio', { name: '14 d' }));
    await waitFor(() =>
      expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('15,710')
    );
  });

  // C10: four small multiples, one "tap or hover" — by the heading, not under each figure.
  it('says "tap or hover" once for its four figures, by the heading', async () => {
    const { container } = render(<NetworkSection />);
    await waitFor(() => expect(screen.getAllByRole('status', { name: /readout$/ }).length).toBe(4));
    expect(sectionsWithManyHints(container)).toEqual([]);
    const hint = container.querySelector('[data-hint="tap-or-hover"]')!;
    expect(hint).toHaveTextContent(/^tap or hover$/);
    expect(hint.parentElement).toContainElement(
      screen.getByRole('heading', { level: 2, name: 'network' })
    );
  });

  // Rubbing × Song print, phase 5 (H2, the Main board): `■ network` as a command line; the hint
  // stays the row's right end, not a note of the heading (it is the page's one hint, and registers
  // in mount order). Re-pinned on purpose (lane R, closing P2-16): it read `--days 14`, the window
  // of three of its figures, while the fourth, Transactions, is per hour over 24 h with its own
  // range. A heading's argument is true of everything under it or is not said: each figure names
  // its window under its headline and its days on its axis.
  it('heads the section as a command with no argument, the hint at the right', async () => {
    const { container } = render(<NetworkSection />);
    const heading = screen.getByRole('heading', { level: 2, name: 'network' });
    expect(heading).toHaveClass('text-section');
    expect(Array.from(heading.children)).toHaveLength(1);
    expect(heading.children[0]).toHaveTextContent(/^network$/);
    // the section is named by its command line
    expect(screen.getByRole('region', { name: 'network' })).toBe(
      container.querySelector('section')
    );
    // what the argument said stands at the figures: a day's window, the transactions' hour
    await waitFor(() => expect(windowOf('home-block-time')).toHaveAttribute('data-window', 'day'));
    expect(windowOf('home-transactions')).toHaveAttribute('data-window', 'hour');
    const hint = container.querySelector('[data-hint="tap-or-hover"]') as HTMLElement;
    expect(heading.parentElement).toBe(hint.parentElement);
    expect(heading.nextElementSibling).toBe(hint);
    expect(container.querySelector('[data-prompt-note]')).toBeNull();
  });

  // Lane U follow-up (user report): hovering a chart made "CKBytes in circulation" below jump — the
  // readout line under the four figures was an empty box until a hover filled it. Hover never moves
  // layout: each row holds its text line idle, and a hover only changes the words in it.
  it('keeps every readout line the same shape before and after a hover', async () => {
    render(<NetworkSection />);
    await waitFor(() => expect(screen.getAllByRole('status', { name: /readout$/ }).length).toBe(4));
    const shape = () =>
      screen.getAllByRole('status', { name: /readout$/ }).map((row) => ({
        label: row.getAttribute('aria-label'),
        className: row.className,
        lines: [...row.children].map((child) => [child.tagName, child.className]),
        // the reading always has text: the words, or a no-break space holding the line
        text: (row.firstElementChild!.textContent ?? '').length > 0,
      }));
    const idle = shape();
    expect(idle.every((row) => row.text)).toBe(true);
    const svg = within(figure('home-uncle-rate')).getByRole('img');
    fireEvent.pointerMove(svg, { clientX: 268 });
    expect(screen.getByRole('status', { name: 'Uncle rate readout' })).toHaveTextContent('·');
    expect(shape()).toEqual(idle);
    fireEvent.pointerLeave(svg);
    expect(shape()).toEqual(idle);
  });

  it('uses exact daily decimals in the headline, caption, and accessible range', async () => {
    server.use(
      http.get(`${API}/charts/average-block-time`, () =>
        HttpResponse.json({
          ...averageBlockTimeChart,
          // 1,005 ms, the whole ms the route sends (lane D1's third round, M1; was '1.005' s)
          data: averageBlockTimeChart.data.map((point, index, all) =>
            index === all.length - 1 ? { ...point, value: '1005' } : point
          ),
        })
      ),
      http.get(`${API}/charts/uncle-rate`, () =>
        HttpResponse.json({
          ...uncleRateChart,
          orphanRateTarget: { numerator: 201, denominator: 20000 },
          data: uncleRateChart.data.map((point, index, all) =>
            index === all.length - 1 ? { ...point, value: '0.01005' } : point
          ),
        })
      )
    );
    render(<NetworkSection />);
    // re-pinned for the coordinator's ruling of 2026-11-19, a shortened figure is cut: 1.005 reads 1.00 and
    // the 1.005% target 1% (were half up, 1.01 and 1.01%)
    await waitFor(() =>
      expect(screen.getByTestId('home-block-time-headline')).toHaveTextContent('1.00')
    );
    expect(within(figure('home-block-time')).getByRole('img')).toHaveAccessibleName(
      /1.00 s on 10-23/
    );
    await waitFor(() =>
      expect(screen.getByTestId('home-uncle-rate-headline')).toHaveTextContent('1.00%')
    );
    // re-pinned on purpose (lists lane P3): "target 1%" in plain words, the day named (it was
    // "daily, NC-Max target 1%")
    // re-pinned (polish 2.1): the day stands under the headline, the target in the sub-label
    expect(screen.getByTestId('home-uncle-rate-subtitle')).toHaveTextContent(/^daily · target 1%$/);
    expect(windowOf('home-uncle-rate')).toHaveTextContent(/^10-23$/);
    fireEvent.pointerMove(within(figure('home-uncle-rate')).getByRole('img'), { clientX: 268 });
    expect(screen.getByTestId('home-uncle-rate-readout')).toHaveTextContent('1.00%');
  });

  it('reads hash rate in H/s and only divides it into PH/s for display', async () => {
    render(<NetworkSection />);
    await waitFor(() =>
      expect(screen.getByTestId('home-hash-rate-headline')).toHaveTextContent('91.75')
    );
    const fig = figure('home-hash-rate');
    // re-pinned on purpose (lists lane P3): the unit beside the value, the day named (it was
    // "daily, PH/s" under a bare "91.75")
    expect(screen.getByTestId('home-hash-rate-headline')).toHaveTextContent(/^91\.75 PH\/s$/);
    expect(screen.getByTestId('home-hash-rate-subtitle')).toHaveTextContent(/^daily average$/);
    expect(windowOf('home-hash-rate')).toHaveTextContent(/^10-23$/);
    expect(within(fig).getByRole('img')).toHaveAccessibleName(
      'Hash rate per day, 10-10 to 10-23, between 91.75 and 103.10 PH/s, 91.75 PH/s on 10-23'
    );
  });

  it('draws the uncle rate against the NC-Max target the API reports', async () => {
    render(<NetworkSection />);
    // re-pinned for the coordinator's ruling of 2026-11-19, a shortened figure is cut (was half up, 2.64%)
    await waitFor(() =>
      expect(screen.getByTestId('home-uncle-rate-headline')).toHaveTextContent('2.63%')
    );
    const fig = figure('home-uncle-rate');
    // re-pinned on purpose (lists lane P3): the day named, the target in plain words
    expect(screen.getByTestId('home-uncle-rate-subtitle')).toHaveTextContent(
      /^daily · target 2\.5%$/
    );
    expect(windowOf('home-uncle-rate')).toHaveTextContent(/^10-23$/);
    const svg = within(fig).getByRole('img');
    expect(svg.querySelector('[data-role="reference"]')).toHaveAttribute('stroke-dasharray', '4 3');
    expect(svg).toHaveAccessibleName(
      /around the NC-Max target of 2.5 percent, 2.63 percent on 10-23/
    );
  });

  it('takes the target from the response, never a constant', async () => {
    server.use(
      http.get(`${API}/charts/uncle-rate`, () =>
        HttpResponse.json({
          ...uncleRateChart,
          orphanRateTarget: { numerator: 1, denominator: 50 },
        })
      )
    );
    render(<NetworkSection />);
    await waitFor(() => expect(figure('home-uncle-rate')).toHaveTextContent('target 2%'));
  });

  it('shows an error, not a chart, when the API omits the target', async () => {
    const { orphanRateTarget: _omitted, ...withoutTarget } = uncleRateChart;
    server.use(http.get(`${API}/charts/uncle-rate`, () => HttpResponse.json(withoutTarget)));
    render(<NetworkSection />);
    const alert = await within(figure('home-uncle-rate')).findByRole('alert');
    expect(alert).toHaveTextContent('the uncle-rate response has no orphanRateTarget');
    expect(within(figure('home-uncle-rate')).queryByRole('img')).not.toBeInTheDocument();
    // re-pinned (polish 2.1): the headline keeps its line, empty and unread, with no window
    expect(screen.getByTestId('home-uncle-rate-headline').textContent).toBe('\u00a0');
    expect(screen.getByTestId('home-uncle-rate-headline')).toHaveAttribute('aria-hidden', 'true');
    expect(windowOf('home-uncle-rate')).toHaveAttribute('data-window', 'pending');
  });

  it('shows the 24 h hourly view by default: the headline is the last full hour, the current hour faint', async () => {
    render(<NetworkSection />);
    const fig = figure('home-transactions');
    // re-pinned (lane C2 topics): the controls board's range, a radio group of the chips joined,
    // 28 px from 640 and 32 below it (it was a group of pressed buttons, 32 px at every width)
    const group = within(fig).getByRole('radiogroup', { name: 'Transactions range' });
    const h24 = within(group).getByRole('radio', { name: '24 h' });
    const d14 = within(group).getByRole('radio', { name: '14 d' });
    expect(h24).toHaveAttribute('aria-checked', 'true');
    expect(d14).toHaveAttribute('aria-checked', 'false');
    expect(h24).toHaveClass('h-8', 'sm:h-7', 'border-jade');
    expect(d14).toHaveClass('-ml-px');

    await waitFor(() =>
      expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('731')
    );
    // The toggle names the range; the headline's window is its last full bucket (re-pinned on
    // purpose, lists lane P3: it named only the bucket, "per hour"; re-pinned again, polish 2.1:
    // the window under the headline, the hour as the chart labels it, the sub-label what a bar
    // counts)
    expect(windowOf('home-transactions')).toHaveTextContent(
      new RegExp(`^${txStats.hourlyData[22].label}$`)
    );
    expect(windowOf('home-transactions')).toHaveAttribute('data-window', 'hour');
    expect(screen.getByTestId('home-transactions-subtitle')).toHaveTextContent(/^per hour$/);
    expect(fig).not.toHaveTextContent(/last 24/);
    const svg = within(fig).getByRole('img');
    const bars = svg.querySelectorAll('[data-bar]');
    expect(bars).toHaveLength(24);
    expect(bars[23]).toHaveAttribute('data-bar', 'inProgress');
    // re-pinned on purpose (polish 2026-11-26, 3.6): it was a sparkline of eighth blocks (rubbing ×
    // Song print, phase 2), a line of glyphs with no scale; now the page's bars from zero on a y
    // axis, as daily activity: the newest complete hour full, the others fainter, the current one
    // hollow and dashed
    for (const b of bars) expect(b.tagName).toBe('rect');
    expect(bars[0]).toHaveAttribute('fill-opacity', '0.45');
    expect(bars[22]).toHaveAttribute('fill-opacity', '1');
    expect(bars[23]).toHaveAttribute('stroke-dasharray', '2 1.5');
    // Hovering the current hour reads its count so far in the caption (centre at x ≈ 267).
    fireEvent.pointerMove(svg, { clientX: 268 });
    expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('326');
    expect(windowOf('home-transactions')).toHaveTextContent('11:00 · in progress');
    fireEvent.pointerLeave(svg);
    expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('731');
    expect(bars[22]).toHaveAttribute('data-bar', 'highlight');
    expect(fig).not.toHaveTextContent(/TXs Last 24 Hours/i);
  });

  it('switches to the 14 d daily view with the same in-progress rule', async () => {
    const user = userEvent.setup();
    render(<NetworkSection />);
    const fig = figure('home-transactions');
    await waitFor(() =>
      expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('731')
    );

    // re-pinned (lane C2 topics): the range's radios (they were pressed buttons)
    await user.click(within(fig).getByRole('radio', { name: '14 d' }));
    expect(within(fig).getByRole('radio', { name: '14 d' })).toHaveAttribute(
      'aria-checked',
      'true'
    );
    expect(within(fig).getByRole('radio', { name: '24 h' })).toHaveAttribute(
      'aria-checked',
      'false'
    );
    expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('15,710');
    // re-pinned on purpose (lists lane P3): the headline's window (it was "per day"); re-pinned
    // again (polish 2.1): the last full day by its date, under the headline
    expect(windowOf('home-transactions')).toHaveAttribute('data-window', 'day');
    expect(screen.getByTestId('home-transactions-subtitle')).toHaveTextContent(/^per day$/);
    expect(fig).not.toHaveTextContent(/last 14/);
    const svg = within(fig).getByRole('img');
    const bars = svg.querySelectorAll('[data-bar]');
    expect(bars).toHaveLength(14);
    expect(bars[13]).toHaveAttribute('data-bar', 'inProgress');
    fireEvent.pointerMove(svg, { clientX: 264 }); // the current day, centre at x ≈ 263.5
    expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent('14,122');
    expect(windowOf('home-transactions')).toHaveTextContent('10-24 · in progress');
    fireEvent.pointerLeave(svg);
    expect(svg).toHaveAccessibleName(/15,710 on the last full day, the current day drawn faint/);
  });

  it('draws every in-progress bucket faint and heads with the newest complete one', async () => {
    // The first minutes of an hour: the previous hour is still in progress too.
    const hourlyData = txStats.hourlyData.map((bucket, i, all) => ({
      ...bucket,
      complete: i < all.length - 2,
    }));
    server.use(
      http.get(`${API}/statistics/tx-stats`, () => HttpResponse.json({ ...txStats, hourlyData }))
    );
    render(<NetworkSection />);
    const fig = figure('home-transactions');
    // 22 complete buckets: the newest complete one is index 21.
    await waitFor(() =>
      expect(screen.getByTestId('home-transactions-headline')).toHaveTextContent(
        hourlyData[21].value.toLocaleString('en-US')
      )
    );
    const bars = within(fig).getByRole('img').querySelectorAll('[data-bar]');
    expect(bars[21]).toHaveAttribute('data-bar', 'highlight');
    expect(bars[22]).toHaveAttribute('data-bar', 'inProgress');
    expect(bars[23]).toHaveAttribute('data-bar', 'inProgress');
    expect(within(fig).getByRole('img')).toHaveAccessibleName(
      /the 2 hours still in progress drawn faint$/
    );
    fireEvent.pointerMove(within(fig).getByRole('img'), { clientX: 258 }); // bar 22, centre ≈ 257.1
    // re-pinned (polish 2.1): a readout's bucket names its window under the headline
    expect(windowOf('home-transactions')).toHaveTextContent(
      `${hourlyData[22].label} · in progress`
    );
  });

  it('shows an empty state for an empty series, which the contract allows', async () => {
    server.use(
      http.get(`${API}/statistics/tx-stats`, () =>
        HttpResponse.json({ currentHour: 0, currentDay: 0, hourlyData: [], dailyData: [] })
      )
    );
    render(<NetworkSection />);
    const fig = figure('home-transactions');
    expect(await within(fig).findByText('No transactions.')).toBeInTheDocument();
    expect(within(fig).queryByRole('alert')).not.toBeInTheDocument();
  });

  it('fails fast when the buckets break the completeness order', async () => {
    const hourlyData = txStats.hourlyData.map((bucket, i) => ({ ...bucket, complete: i !== 3 }));
    server.use(
      http.get(`${API}/statistics/tx-stats`, () => HttpResponse.json({ ...txStats, hourlyData }))
    );
    render(<NetworkSection />);
    const alert = await within(figure('home-transactions')).findByRole('alert');
    expect(alert).toHaveTextContent(/complete bucket .* follows in-progress bucket/);
  });

  it('turns a failed fetch into an error state', async () => {
    server.use(
      http.get(`${API}/charts/average-block-time`, () =>
        HttpResponse.json({ error: 'boom' }, { status: 500 })
      )
    );
    render(<NetworkSection />);
    const alert = await within(figure('home-block-time')).findByRole('alert');
    expect(alert).toHaveTextContent(/Failed to load/);
  });
});

import { fullText } from '@/__tests__/utils/full-text';
import { render, screen, fireEvent, within } from '@/__tests__/utils/test-utils';
import { CapacityHistory } from '@/components/asset/capacity-history';
import type { AssetCapacityHistory } from '@/lib/api';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { clusterCapacityHistoryProducer } from '@/__tests__/msw/fixtures/item-producer';
import { yTickLabels } from '@/__tests__/utils/y-ticks';
const history: AssetCapacityHistory = {
  source: 'indexedChainTimeUtc8',
  completeThrough: '2023-11-14',
  anchor: { blockNumber: 999, blockHash: '0x' + '11'.repeat(32), chainTime: '1700000000000' },
  title: 'Capacity',
  series: [],
  data: Array.from({ length: 14 }, (_, i) => ({
    date: `2023-11-${String(i + 1).padStart(2, '0')}`,
    values: {
      occupiedCapacity: '6100000000',
      freeCapacity: String(BigInt(3900000000) + BigInt(i)),
      // the whole the day's cells hold, as the route states it (lane p-assets)
      capacity: String(BigInt(10000000000) + BigInt(i)),
    },
  })),
};
it('preserves single shannons, complete-day cutoff and shared capacity/transfer range', () => {
  render(
    <CapacityHistory
      assetClass="objects"
      subject="Collection"
      history={history}
      weekly={[
        {
          weekStart: '2023-11-06',
          mintTransactions: 2,
          transferTransactions: 7,
          burnTransactions: 1,
        },
      ]}
    />
  );
  const readout = screen.getByLabelText('History readout');
  // re-pinned on purpose (polish 2026-11-26, 3.4): the readout reads at the head's precision, two
  // short lines; a single shannon stays in the figure's title (it read 100.00000013 and the free
  // 39.00000013 in a grid of eight-decimal pairs)
  expect(readout).toHaveTextContent('held 100 CKB');
  expect(readout.querySelector('[title="100.00000013 CKB"]')).not.toBeNull();
  // Lane P: the complete-day scope is the hover of the reading's day.
  expect(readout.querySelector('[title^="complete UTC+8 days through 2023-11-14"]')).not.toBeNull();
  // re-pinned (lane c2-assets): the range is the controls board's RangeSelect, a radio group whose
  // spans are spelled "1 w" (was a group of pressed buttons, "1W")
  const range = screen.getByRole('radiogroup', { name: 'History time range' });
  fireEvent.click(within(range).getByRole('radio', { name: '1 w' }));
  expect(within(range).getByRole('radio', { name: '1 w' })).toHaveAttribute('aria-checked', 'true');
  // re-pinned on purpose (lane P2's third round, item 7): a series of one week is said in words and draws no chart, so the one week of the
  // series draws no chart at any range, and no empty one either (it said "No data in this range."
  // under a chart of no bar)
  expect(screen.queryByRole('img', { name: /per week/ })).toBeNull();
  expect(screen.queryByText('No data in this range.')).toBeNull();
  expect(readout.querySelector('[title="100.00000013 CKB"]')).not.toBeNull();
});
// lane exactness, part B (the third read's S4): one name for a held point's parts on every route;
// an API older than this page sent used and unused, and is refused by name, never read as a
// missing figure
it('refuses an older API\u2019s used and unused by name', () => {
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  expect(() =>
    render(
      <CapacityHistory
        assetClass="objects"
        subject="Older"
        history={{
          ...history,
          data: [{ date: '2023-11-01', values: { used: '1', unused: '1', capacity: '2' } }],
        }}
        weekly={[]}
      />
    )
  ).toThrow(
    'Older 2023-11-01: the API sends used and unused, not occupiedCapacity and freeCapacity: it is older than this page'
  );
  log.mockRestore();
});
it('rejects an incomplete calendar day and missing exact occupied state', () => {
  const log = vi.spyOn(console, 'error').mockImplementation(() => {});
  expect(() =>
    render(
      <CapacityHistory
        assetClass="objects"
        subject="Broken"
        history={{ ...history, completeThrough: '2023-11-13' }}
        weekly={[]}
      />
    )
  ).toThrow('incomplete day');
  expect(() =>
    render(
      <CapacityHistory
        assetClass="objects"
        subject="Broken"
        // re-pinned on purpose (lane p-assets): the day states its capacity, so its missing
        // occupied part is the fault read (it read occupied first, before capacity was sent)
        history={{
          ...history,
          data: [{ date: '2023-11-01', values: { freeCapacity: '1', capacity: '1' } }],
        }}
        weekly={[]}
      />
    )
  ).toThrow('occupied');
  // a day without the whole its cells hold, which the route states, fails too: the page sums
  // nothing in its place
  expect(
    () =>
      render(
        <CapacityHistory
          assetClass="objects"
          subject="Broken"
          history={{
            ...history,
            data: [{ date: '2023-11-01', values: { occupiedCapacity: '1', freeCapacity: '1' } }],
          }}
          weekly={[]}
        />
      )
    // re-pinned on purpose (lane P2's fifth round, item 3): the route states each day's capacity from
    // this plan on; a day without it is from an API older than this page, refused by name (it was
    // "Broken 2023-11-01: capacity", the number reader's message)
  ).toThrow('Broken 2023-11-01: the API sends no capacity: it is older than this page');
  // Lane P2's third round (item 13): the day's free part is the route's `freeCapacity`, read beside the
  // other two (it was capacity − occupied, in the page): a day without it fails, and parts that do
  // not make the whole are refused
  expect(() =>
    render(
      <CapacityHistory
        assetClass="objects"
        subject="Broken"
        history={{
          ...history,
          data: [{ date: '2023-11-01', values: { occupiedCapacity: '1', capacity: '2' } }],
        }}
        weekly={[]}
      />
    )
  ).toThrow('Broken 2023-11-01: the API sends no freeCapacity: it is older than this page');
  expect(() =>
    render(
      <CapacityHistory
        assetClass="objects"
        subject="Broken"
        history={{
          ...history,
          data: [
            {
              date: '2023-11-01',
              values: { occupiedCapacity: '1', freeCapacity: '2', capacity: '2' },
            },
          ],
        }}
        weekly={[]}
      />
    )
  ).toThrow('2023-11-01: occupied 1 and free 2 do not make the capacity 2');
  log.mockRestore();
});

it.each([928, 358])(
  'draws real producer micro-CKB capacity at %spx without duplicate zero ticks or invalid geometry',
  (width) => {
    stubChartWidth(width);
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(
        <CapacityHistory
          assetClass="objects"
          subject="Producer collection"
          history={clusterCapacityHistoryProducer}
          weekly={[]}
        />
      );
      const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
      // Re-pinned with U-19 (UI review 2026-11-14): the round values are dim labels in the gutter
      // left of the plot, the baseline's 0 among them (it was left out inside the plot, where it
      // would sit on the data). No value is written twice.
      expect(plot.querySelectorAll('[data-role="y-tick"]')).toHaveLength(0);
      const ticks = yTickLabels(plot).map((t) => t.textContent);
      // and, since the lane A5 follow-up, bare: the plot's name says CKB once
      expect(ticks).toContain('0.0000005');
      expect(ticks).toContain('0');
      expect(plot.querySelector('[data-role="chart-name"]')).toHaveTextContent('CKB');
      expect(new Set(ticks).size).toBe(ticks.length);
      expect(plot.outerHTML).not.toMatch(/NaN|Infinity/);
      expect(errors).not.toHaveBeenCalled();
      // re-pinned on purpose (lane P2's follow-up, item 5): a readout writes the exact value, its trailing
      // zeros dropped (it wrote the column's padded "0.00000120")
      expect(screen.getByLabelText('History readout')).toHaveTextContent('0.0000012 CKB');
      fireEvent.keyDown(plot, { key: 'ArrowLeft' });
      expect(screen.getByLabelText('History readout')).toHaveTextContent('0.000001 CKB');
    } finally {
      vi.restoreAllMocks();
      vi.unstubAllGlobals();
    }
  }
);

it('says why a collection has no weekly transfers instead of drawing an empty chart (OB-K2)', () => {
  render(
    <CapacityHistory
      assetClass="objects"
      subject="Identity collection"
      history={history}
      weekly={{ unavailable: 'Weekly transfer totals are not indexed for identity collections' }}
    />
  );
  // re-pinned exactly (lane C6's fix round): the reason is the week line's first fact, its dot
  // closing it before the peak's
  expect(
    screen.getByText(
      fullText(
        'Weekly transfer totals are not indexed for identity collections · peak 100 CKB on 2023-11-14'
      )
    )
  ).toHaveAttribute('data-role', 'readout-week');
  expect(screen.queryByText('No completed weekly total for this day')).not.toBeInTheDocument();
  expect(screen.queryByRole('img', { name: 'Transfers per week, transfers' })).toBeNull();
});

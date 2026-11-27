import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import fixture from '@/__tests__/fixtures/scripts/joyid-family-detail.json';
import { ScriptHistoryFigure } from '@/components/scripts/script-family-board';
import { AssetHistory } from '@/components/asset/asset-history';
import { Chart, MIN_PLOT_HEIGHT } from '@/components/ui/chart';

/**
 * Polish 2026-11-26, fix round G2: a plot keeps the least height its marks need; its name, key and
 * note never take it under that. The script page's lower history plot is 96 px: with a one-line
 * name its marks had 36 px; a two-line name at phone width left 20, and a cut note of two or three
 * lines (16 px a line) took its top under its foot, a negative clip and no mark at all. A history's
 * cuts are said once for the figure, in a note outside the plots.
 */

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const CKB = BigInt(100_000_000);
const date = (i: number) =>
  new Date(Date.UTC(2023, 9, 7) + i * 86_400_000).toISOString().slice(0, 10);
/** 100 days of a script's cells, the occupied part spiking on three of them (rare: spikes). */
const chart = {
  ...fixture.chart,
  data: Array.from({ length: 100 }, (_, i) => {
    const occupied = BigInt(i === 30 || i === 31 || i === 32 ? 900_000 : 55 + (i % 4)) * CKB;
    const free = BigInt(1_000 + (i % 5)) * CKB;
    return {
      date: date(i),
      values: {
        occupiedCapacity: occupied.toString(),
        freeCapacity: free.toString(),
        capacity: (occupied + free).toString(),
      },
    };
  }),
};

const plotHeight = (svg: Element) =>
  Number(svg.getAttribute('data-plot-bottom')) - Number(svg.getAttribute('data-plot-top'));

describe('a plot keeps its marks’ least height (fix round G2)', () => {
  it('draws the 96 px script plot whole at phone width, its cut said once outside the plots', () => {
    stubChartWidth(328);
    render(
      <ScriptHistoryFigure
        family={fixture.family as never}
        chart={chart as never}
        lineage={null}
        numbers={new Map()}
        active={null}
        onActive={() => {}}
      />
    );
    const lower = screen.getByRole('img', { name: /Occupied by those cells/ });
    // its name takes two lines at this width: the plot keeps its marks' height and grows
    expect(lower.querySelectorAll('[data-role="chart-name"] tspan').length).toBeGreaterThan(1);
    expect(plotHeight(lower)).toBeGreaterThanOrEqual(MIN_PLOT_HEIGHT);
    // the cut is marked on the plot, its words in no plot
    expect(lower.querySelectorAll('[data-cut]').length).toBe(3);
    for (const svg of screen.getAllByRole('img'))
      expect(svg.querySelector('[data-role="axis-cap"] text')).toBeNull();
    const note = document.querySelector('[data-role="cut-note"]')!;
    expect(note).not.toBeNull();
    expect(note.textContent!.replace(/\u00a0/g, ' ')).toMatch(/3 days above this scale/);
    expect(document.querySelectorAll('[data-role="cut-note"]')).toHaveLength(1);
  });

  it('says a token history’s cuts once for the figure, outside its plots', () => {
    stubChartWidth(328);
    const daily = Array.from({ length: 60 }, (_, i) => {
      const total = BigInt(i >= 20 && i < 22 ? 9_000_000 : 800_000 + (i % 5) * 1_000) * CKB;
      const occupied = total / BigInt(10);
      return {
        date: date(i),
        capacity: total.toString(),
        occupiedCapacity: occupied.toString(),
        freeCapacity: (total - occupied).toString(),
      };
    });
    render(
      <AssetHistory
        assetClass="tokens"
        weeklyNoun="transfers"
        daily={daily}
        weekly={[]}
        completeThrough={daily.at(-1)!.date}
      />
    );
    const plot = screen.getByRole('img', { name: 'CKB held in its cells, CKB' });
    expect(plot.querySelector('[data-role="axis-cap"] text')).toBeNull();
    expect(plot.querySelectorAll('[data-cut]')).toHaveLength(2);
    expect(
      document.querySelector('[data-role="cut-note"]')!.textContent!.replace(/\u00a0/g, ' ')
    ).toMatch(/2 days above this scale/);
  });

  it('grows a chart whose name takes more lines, its plot never under its marks’ least height', () => {
    stubChartWidth(200);
    const data = Array.from({ length: 10 }, (_, i) => ({
      label: date(i),
      values: { v: String(10 + (i % 3)) },
    }));
    const { container } = render(
      <Chart
        title="Short"
        subtitle="x"
        data={data}
        series={[{ key: 'v', label: 'v' }]}
        unit="CKB"
        height={96}
        formatValue={(v) => v}
        plotUnit="CKB occupied by those cells' own bytes"
        bareTicks
        plotLeft={48}
      />
    );
    const svg = container.querySelector('svg')!;
    expect(plotHeight(svg)).toBeGreaterThanOrEqual(MIN_PLOT_HEIGHT);
    expect(Number(svg.getAttribute('height'))).toBeGreaterThan(96);
  });
});

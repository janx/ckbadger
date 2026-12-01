import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, within } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { ChartDetail } from '@/components/charts/chart-detail';
import { ChartSmallMultiple } from '@/components/charts/chart-small-multiple';
import { CHARTS } from '@/components/charts/chart-catalogue';
import type { ChartValueAxisInput } from '@/components/ui/chart';
import { MINUS } from '@/lib/chart-ticks';
import { unitAfter } from '@/lib/format-unit';

/**
 * The D1 lane's second follow-up, item 3 (the lead's ruling): an axis tick is a mark at a value the
 * scale chose, and its label is that value — neither a rounded nor a cut form of it, which would put
 * the line at another number than it says. Every chart of the catalogue is drawn on its page and
 * its index card from the hero fixtures (each slug's real domain shapes), in the scale it opens on
 * and, where it offers log, in linear too; each drawn value axis is read back through the chart's
 * own `chartValueAxis`, and every tick's label must parse back to the tick's value exactly.
 */

vi.mock('@/lib/api', async () => {
  const { CHART_FIXTURES: fixtures } = await import('./chart-hero-fixtures');
  const methods = Object.fromEntries(
    Object.keys(fixtures).map((name) => [name, vi.fn(async () => fixtures[name])])
  );
  return {
    api: {
      ...methods,
      getNetworkStats: vi.fn(async () => ({ syncStatus: { chartDataMayBeIncomplete: false } })),
      getHardforkEvents: vi.fn(async () => ({ events: [] })),
      getBlocksByDay: vi.fn(async (date: string) => ({
        date,
        startMs: 0,
        endMs: 86_400_000,
        first: { number: 20_000_000, hash: `0x${'01'.repeat(32)}` },
        last: { number: 20_008_000, hash: `0x${'02'.repeat(32)}` },
        blocksCount: 8001,
        complete: true,
      })),
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
const drawn = vi.hoisted(() => [] as Record<string, unknown>[]);
vi.mock('@/components/ui/chart', async () => {
  const actual =
    await vi.importActual<typeof import('@/components/ui/chart')>('@/components/ui/chart');
  return {
    ...actual,
    Chart: (props: Record<string, unknown>) => {
      drawn.push(props);
      return <div role="img" aria-label={String(props.title)} />;
    },
  };
});

/** A number's exact decimal digits, sign and exponent resolved: `-1.5e-7` → `-0.00000015`. */
function exactDecimal(text: string): string {
  const match = /^(-)?(\d+)(?:\.(\d+))?(?:e([+-]?\d+))?$/.exec(text);
  if (!match) throw new Error(`not a decimal: ${text}`);
  const [, sign = '', whole, fraction = '', exponent = '0'] = match;
  const digits = `${whole}${fraction}`;
  const point = whole.length + Number(exponent);
  const padded =
    point <= 0
      ? `0.${'0'.repeat(-point)}${digits}`
      : point >= digits.length
        ? `${digits}${'0'.repeat(point - digits.length)}`
        : `${digits.slice(0, point)}.${digits.slice(point)}`;
  const [w, f = ''] = padded.split('.');
  const wholePart = w.replace(/^0+(?=\d)/, '');
  const fractionPart = f.replace(/0+$/, '');
  const out = fractionPart ? `${wholePart}.${fractionPart}` : wholePart;
  return out === '0' ? '0' : `${sign}${out}`;
}

/** What a tick's label says, as an exact decimal: `1.2345k` → `1234.5`, `−6,000` → `-6000`. */
function labelValue(label: string): string {
  const match = /^(−)?([\d,]+(?:\.\d+)?(?:e[+-]?\d+)?)([kMB])?$/.exec(label);
  if (!match) throw new Error(`tick label ${JSON.stringify(label)} is not a bare number`);
  const [, minus, number, suffix] = match;
  const power = suffix ? { k: 3, M: 6, B: 9 }[suffix as 'k' | 'M' | 'B'] : 0;
  const [mantissa, exponent = '0'] = number.replace(/,/g, '').split('e');
  return exactDecimal(`${minus ? '-' : ''}${mantissa}e${Number(exponent) + power}`);
}

/**
 * Every drawn tick whose label is not its value, or which does not stand at its value's place:
 * `slug view: value → label`. A tick's value is the axis's own `tickValues` (lane K6's fix round,
 * the lead's ruling R4): on a log axis a round value's place is its logarithm, and `10 ** place`
 * is not the value (12,000's is 12000.000000000007), which this gate read until then; it read every
 * log tick as a whole decade, and passed only because every page opened on decades. Now a tick's
 * label must state its own value exactly, and its place must be that value (linear) or exactly its
 * value's `Math.log10` (log), the place every point is drawn at.
 */
function offTicks(name: string, props: Record<string, unknown>): string[] {
  const input = props as unknown as ChartValueAxisInput;
  const views: [string, ChartValueAxisInput][] = [[String(input.yScale ?? 'linear'), input]];
  // a page that opens on log offers linear too: the reader's other scale
  if (input.yScale === 'log') views.push(['linear', { ...input, yScale: 'linear' }]);
  return views.flatMap(([scale, view]) => {
    const axis = actualChartValueAxis(view);
    if (!axis.ticks) return [];
    // a tile's values carry their unit (polish 2026-11-26, 3.3): the label is the value and
    // exactly that unit after it
    const unit = view.axisUnit ? unitAfter(view.axisUnit) : '';
    const where = `${name} ${String(input.title)} (${scale})`;
    if (axis.tickValues.length !== axis.ticks.values.length)
      return [`${where}: ${axis.ticks.values.length} places, ${axis.tickValues.length} values`];
    return axis.ticks.values.flatMap((place, i) => {
      const tick = axis.tickValues[i];
      const label = axis.labels[i];
      const off: string[] = [];
      if (place !== (scale === 'log' ? Math.log10(tick) : tick))
        off.push(`${where}: ${tick} stands at ${place}, not its own place`);
      if (unit && !label.endsWith(unit))
        return [...off, `${where}: ${label} lacks its unit "${unit}"`];
      const said = labelValue(label.slice(0, label.length - unit.length).replace(MINUS, '−'));
      if (said !== exactDecimal(String(tick))) off.push(`${where}: ${String(tick)} → ${label}`);
      return off;
    });
  });
}

let actualChartValueAxis: typeof import('@/components/ui/chart').chartValueAxis;

beforeEach(async () => {
  drawn.length = 0;
  ({ chartValueAxis: actualChartValueAxis } =
    await vi.importActual<typeof import('@/components/ui/chart')>('@/components/ui/chart'));
});

describe('an axis tick’s label is exactly its value, on every chart page and card', () => {
  it('reads the parser this test reads labels with', () => {
    expect(labelValue('1.2345k')).toBe('1234.5');
    expect(labelValue('−6,000')).toBe('-6000');
    expect(labelValue('2.50')).toBe('2.5');
    expect(labelValue('1e-9')).toBe('0.000000001');
    expect(exactDecimal(String(10 ** 4.5))).toBe('31622.776601683792');
  });

  for (const definition of CHARTS) {
    it(`${definition.slug}: every drawn tick says its value, under every range and scale`, async () => {
      render(<ChartDetail slug={definition.slug} />);
      await screen.findByTestId('figure-eyebrow');
      // every state a reader can reach (lane K6's fix round, R4): each combination of the page's
      // radio groups, whose log windows are round values (the opening views are all decades)
      const groups = () => screen.queryAllByRole('radiogroup');
      const sizes = groups().map((group) => within(group).getAllByRole('radio').length);
      const combinations = sizes.reduce<number[][]>(
        (all, size) => all.flatMap((c) => Array.from({ length: size }, (_, o) => [...c, o])),
        [[]]
      );
      for (const combination of combinations)
        combination.forEach((option, g) =>
          fireEvent.click(within(groups()[g]).getAllByRole('radio')[option])
        );
      render(<ChartSmallMultiple definition={definition} />);
      await screen.findByRole('group', { name: `${definition.title} current readout` });
      const off = drawn.flatMap((props) => offTicks(definition.slug, props));
      expect(off).toEqual([]);
    });
  }
});

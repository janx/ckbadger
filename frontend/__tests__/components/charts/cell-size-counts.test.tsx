import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import { render } from '../../utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
import { SVG_TEXT, lineAscentPx } from '@/lib/chart-type';
import { textPx } from '@/lib/type-metrics';

/**
 * Polish 2026-11-26, fix round (the author's question 1, the lead's ruling: option b): four of
 * Cell size's six buckets stood a pixel tall under two buckets of 942,710 and 501,412 cells. Each
 * bucket's exact count stands over its bar: data, not ornament, and it bends no scale.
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
    },
  };
});
vi.mock('@/components/layout/header', () => ({ Header: () => <div>Header</div> }));
vi.mock('@/components/charts/chart-small-multiple', () => ({
  ChartSmallMultiple: () => <div>Related preview</div>,
}));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** A text's box at the label size: its run and its line over the baseline. */
function box(text: Element) {
  const x = Number(text.getAttribute('x'));
  const y = Number(text.getAttribute('y'));
  const w = textPx(text.textContent!.length, SVG_TEXT.label);
  return { x0: x - w / 2, x1: x + w / 2, y0: y - lineAscentPx(SVG_TEXT.label), y1: y };
}

describe('Cell size: each bucket’s count over its bar', () => {
  for (const width of [1232, 358]) {
    it(`writes every bucket's exact count, each clear of the others, at ${width} px`, async () => {
      stubChartWidth(width);
      render(<ChartDetail slug="cell-size-distribution" />);
      const plot = await screen.findByRole('img', { name: /^Cell size/ });
      const counts = [...plot.querySelectorAll('[data-role="bar-count"]')];
      expect(counts.map((c) => c.textContent)).toEqual([
        '911,281',
        '90,000',
        '9,000',
        '900',
        '90',
        '9',
      ]);
      const viewWidth = Number(plot.getAttribute('width'));
      const boxes = counts.map(box);
      for (const b of boxes) {
        expect(b.x0).toBeGreaterThanOrEqual(0);
        expect(b.x1).toBeLessThanOrEqual(viewWidth);
      }
      for (let i = 0; i < boxes.length; i++)
        for (let j = i + 1; j < boxes.length; j++) {
          const [a, b] = [boxes[i], boxes[j]];
          const apart = a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0;
          expect(apart, `${counts[i].textContent} and ${counts[j].textContent}`).toBe(true);
        }
    });
  }

  it('writes them in the chart’s type role, never on the index tile', async () => {
    stubChartWidth(1232);
    render(<ChartDetail slug="cell-size-distribution" />);
    const plot = await screen.findByRole('img', { name: /^Cell size/ });
    for (const count of plot.querySelectorAll('[data-role="bar-count"]'))
      expect(count).toHaveAttribute('font-size', String(SVG_TEXT.label));
  });
});

import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@/__tests__/utils/test-utils';
import { stubChartWidth } from '@/__tests__/utils/chart-width';
import { ChartDetail } from '@/components/charts/chart-detail';
import { CHARTS } from '@/components/charts/chart-catalogue';

/**
 * Lane K6: no test clicked a chart page's controls, and a click on a range or a scale gave the crash
 * page on eleven pages of main at 295bd545 (a log axis under a decade). Here every chart page of the
 * catalogue is drawn from the hero fixtures (each slug's domain shapes) and every combination of
 * its controls is clicked (each radio group of the page: the range, the scale, a share stack's
 * view), at a phone's figure (358 px) and a desktop's (1,232 px): each draws its figure, or its
 * ranking, and nothing throws.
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
vi.mock('@/components/charts/chart-small-multiple', () => ({ ChartSmallMultiple: () => null }));
vi.mock('@/components/charts/blocks-of-day', () => ({ BlocksOfDay: () => null }));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Every choice of one option in each group, in the groups' order. */
function combinations(sizes: readonly number[]): number[][] {
  return sizes.reduce<number[][]>(
    (all, size) => all.flatMap((c) => Array.from({ length: size }, (_, o) => [...c, o])),
    [[]]
  );
}

describe('every chart page draws under every combination of its controls (lane K6)', () => {
  for (const definition of CHARTS)
    for (const width of [358, 1232])
      it(`${definition.slug} at ${width} px`, async () => {
        stubChartWidth(width);
        render(<ChartDetail slug={definition.slug} />);
        await screen.findByTestId('figure-eyebrow');
        const groups = () => screen.queryAllByRole('radiogroup');
        const sizes = groups().map((group) => within(group).getAllByRole('radio').length);
        const drawn = () =>
          screen.queryAllByRole('img', { name: new RegExp(`^${definition.title},`) }).length +
          screen.queryAllByRole('list', { name: `${definition.title} ranking` }).length;
        for (const combination of combinations(sizes)) {
          combination.forEach((option, g) =>
            fireEvent.click(within(groups()[g]).getAllByRole('radio')[option])
          );
          const words = combination
            .map((option, g) => within(groups()[g]).getAllByRole('radio')[option].textContent)
            .join(' ');
          expect(drawn(), `${definition.slug} [${words}]`).toBeGreaterThan(0);
        }
      });
});

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { stubChartWidth, stubPointerEvents } from '@/__tests__/utils/chart-width';
import { Chart } from '@/components/ui/chart';

// Polish lane O (lane J's leftover): a chart's screen-reader live region (a pointer's reading when
// no readout line is pinned) wrote the series' raw values, on a share chart the six-place carrier
// ("41.234567%") the page shows cut ("41.23%"). It writes what the legend writes, the chart's
// `formatValue`, and the unit after it.
describe('a chart’s live region reads the figure the page shows', () => {
  beforeEach(() => {
    stubChartWidth(480);
    stubPointerEvents();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('announces the share cut as its legend writes it, never its carrier', () => {
    const { container } = render(
      <Chart
        title="Circulation"
        subtitle="daily"
        data={[
          { label: '2026-10-28', values: { share: '41.234567' } },
          { label: '2026-10-29', values: { share: '41.987654' } },
        ]}
        series={[{ key: 'share', label: 'Deposited', color: 'var(--c-jade)' }]}
        unit="%"
        formatValue={(v) => v.replace(/^(\d+\.\d{2})\d*$/, '$1')}
        hideCaption
      />
    );
    fireEvent.pointerMove(screen.getByRole('img', { name: 'Circulation, %' }), { clientX: 0 });
    const live = container.querySelector('[aria-live="polite"]')!;
    expect(live).toHaveTextContent(/^2026-10-28: Deposited 41\.23%$/);
    expect(live).not.toHaveTextContent('41.234567');
  });
});

import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@/__tests__/utils/test-utils';
import { ChartSyncNote } from '@/components/charts/chart-sync-note';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';

// Lane "rvom harvest, no re-sync", round 5: the charts said their data "may be incomplete while the
// indexer synchronizes history" over an indexer that had stopped five hours earlier. The note
// stands while the store is more than 1,000 blocks behind (`chartDataMayBeIncomplete`, the lag
// alone), in the words of the API's verdict.
describe('ChartSyncNote', () => {
  const note = () => screen.getByRole('status');

  it('says the indexer synchronizes history only while it writes', () => {
    render(<ChartSyncNote status={syncStatusOf('bulk', INDEXER.running, 2_000)} />);
    expect(note()).toHaveTextContent(
      /^Chart data may be incomplete while the indexer synchronizes history\.$/
    );
  });

  it('says how far behind the index is, and that nothing is written, while the indexer does not write', () => {
    for (const indexer of [INDEXER.stopped, INDEXER.silent, INDEXER.none]) {
      const { unmount } = render(
        <ChartSyncNote status={syncStatusOf('stalled', indexer, 1_985)} />
      );
      expect(note(), indexer.state).toHaveTextContent(
        /^Chart data may be incomplete: the index is 1,985 blocks behind the node, and its indexer is not writing\.$/
      );
      expect(note()).not.toHaveTextContent(/synchroniz/);
      unmount();
    }
  });

  it('says only that the index is behind for the vitals of an API older than the page', () => {
    render(<ChartSyncNote status={olderAnswer(syncStatusOf('bulk', INDEXER.running, 2_000))} />);
    expect(note()).toHaveTextContent(
      /^Chart data may be incomplete: the index is behind the node\.$/
    );
  });

  it('draws nothing while the data has its history, whatever the indexer does', () => {
    for (const status of [
      undefined,
      syncStatusOf('synced', INDEXER.running, 0),
      syncStatusOf('normal', INDEXER.running, 150),
      syncStatusOf('stalled', INDEXER.stopped, 150),
    ]) {
      const { container, unmount } = render(<ChartSyncNote status={status} />);
      expect(container).toBeEmptyDOMElement();
      unmount();
    }
  });

  it('keeps the note’s look, within the measure, and the chart page’s spacing', () => {
    const { unmount } = render(
      <ChartSyncNote status={syncStatusOf('stalled', INDEXER.stopped, 2_000)} spaced />
    );
    expect(note()).toHaveClass(
      'text-warning',
      'border-warning/30',
      'bg-warning/10',
      'max-w-measure',
      'mb-5'
    );
    unmount();
    render(<ChartSyncNote status={syncStatusOf('stalled', INDEXER.stopped, 2_000)} />);
    expect(note()).not.toHaveClass('mb-5');
  });

  it('throws an answer that contradicts itself: far behind, yet synced', () => {
    const contradiction = {
      ...syncStatusOf('synced', INDEXER.running, 0),
      chartDataMayBeIncomplete: true,
    };
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      expect(() => render(<ChartSyncNote status={contradiction} />)).toThrow(
        'syncStatus: chartDataMayBeIncomplete with syncMode "synced"'
      );
    } finally {
      log.mockRestore();
    }
  });
});

// Lane U second fix round, READ-U U3: the Net row's sum was formed two or three times a render (the
// CKB track's width, then the row, each in its own read-error boundary, the row's now dead). It is
// formed once, in the section's boundary, and read by the widths and the row alike; where it cannot
// be formed (the parties' changes do not add up to compensation less the fee: an upstream fault) the
// section says so in its place with the transaction and the terms, and draws no table and no card:
// a table whose sum is wrong is not drawn as if it were right.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { feedSamples } from '@/__tests__/msw/fixtures/home';
import { activityRead } from '@/__tests__/utils/activity-read';
import { BalanceChanges } from '@/components/transaction/balance-changes';

const formed = vi.hoisted(() => ({ calls: 0 }));
vi.mock('@/lib/tx-detail-model', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/lib/tx-detail-model')>();
  return {
    ...actual,
    balanceNet: (...args: Parameters<typeof actual.balanceNet>) => {
      formed.calls += 1;
      return actual.balanceNet(...args);
    },
  };
});

// the section's box at a stated width from its first render, so a render is one render
const box = vi.hoisted(() => ({ width: 912 }));
vi.mock('@/hooks/useElementWidth', () => ({
  useElementWidth: () => [() => {}, box.width],
}));

const sample = () => activityRead({ ...feedSamples.objectTransfer });

afterEach(() => {
  vi.unstubAllGlobals();
  formed.calls = 0;
});

describe('Balance changes forms its Net sum once (READ-U U3)', () => {
  it.each([912, 358])('forms it once a render, at %i px', (width) => {
    box.width = width;
    render(<BalanceChanges activity={sample()} fee="64119" compensation={null} />);
    expect(screen.getByTestId('tx-balance-net')).toHaveTextContent('minus the fee');
    expect(formed.calls).toBe(1);
  });

  it.each([912, 358])(
    'says in its place, with the transaction and the terms, a sum that is not compensation less the fee, at %i px',
    (width) => {
      box.width = width;
      const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
      try {
        const a = sample();
        render(<BalanceChanges activity={a} fee="58803" compensation={null} />);
        const section = screen
          .getByRole('heading', { name: 'Balance changes' })
          .closest('section')!;
        const errors = within(section).getAllByTestId('activity-read-error');
        expect(errors).toHaveLength(1);
        expect(errors[0]).toHaveTextContent(
          `${a.txHash}: participant CKB changes sum to -64119, expected -58803 (compensation 0 less the fee 58803)`
        );
        expect(within(section).queryByRole('table')).toBeNull();
        expect(within(section).queryByRole('list')).toBeNull();
      } finally {
        quiet.mockRestore();
      }
    }
  );
});

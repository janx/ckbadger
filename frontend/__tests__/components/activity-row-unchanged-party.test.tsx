import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@/__tests__/utils/test-utils';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import type { ParticipantInfo } from '@/lib/api';
import { activityRead } from '@/__tests__/utils/activity-read';

// Polish lane O (7.3): every UTXOSwap row ended with a party of 0 CKB (the pool's lock, its cell
// taken and given back whole). A party whose every change is nothing (no CKB, no bytes, no item)
// folds: the row says once how many took part with no change, and that line opens them in place.
// A party a page is about (the address page's own) is never folded.

function party(seed: string, ckbDelta: string, usedDelta = '0'): ParticipantInfo {
  return {
    address: seededAddress(seed),
    lockHash: `0x${seed.padStart(64, '0')}`,
    lockHashPrefix: null,
    lockKind: 'Default Lock',
    roles: [],
    tags: 0,
    ckbDelta,
    usedDelta,
    itemDeltas: [],
    sent: false,
  };
}

function row(participants: ParticipantInfo[]): ActivityRowData {
  return activityRead({
    txHash: `0x${'fe'.repeat(32)}`,
    blockNumber: 20595107,
    timestamp: String(Date.now() - 50_000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants,
  });
}

const settled = row([
  party('agjrwnvc', '-42599000000'),
  party('qctrfgmc', '71399000000', '20700000000'),
  party('qgw8xxul', '0'),
]);

describe('a party that changed nothing folds, said once (polish 7.3)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  for (const width of [390, 1280])
    it(`folds it behind one line that opens it in place, at ${width}`, () => {
      atViewportWidth(width);
      const { container } = render(<ActivityRow activity={settled} />);
      const lines = () => [...container.querySelectorAll('[data-role="participant"]')];
      expect(lines()).toHaveLength(2);
      expect(container).not.toHaveTextContent(/(^|[^\d,.])0 CKB/);
      const fold = screen.getByRole('button', { name: /^\+1\sparticipant with no change$/ });
      expect(fold).toHaveAttribute('aria-expanded', 'false');
      fireEvent.click(fold);
      expect(lines()).toHaveLength(3);
      expect(lines()[2].querySelector('[data-role="ckb"]')).toHaveTextContent(/^0 CKB$/);
      expect(screen.getByRole('button', { name: 'fewer' })).toHaveAttribute(
        'aria-expanded',
        'true'
      );
    });

  it('says how many where several changed nothing', () => {
    atViewportWidth(1280);
    render(
      <ActivityRow
        activity={row([party('a1', '-100000000'), party('b2', '0'), party('c3', '0')])}
      />
    );
    expect(
      screen.getByRole('button', { name: /^\+2\sparticipants with no change$/ })
    ).toBeInTheDocument();
  });

  it('never folds a party that moved bytes, though its CKB is the same', () => {
    atViewportWidth(1280);
    const { container } = render(
      <ActivityRow activity={row([party('a1', '-100000000'), party('b2', '0', '6100000000')])} />
    );
    expect(container.querySelectorAll('[data-role="participant"]')).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /with no change/ })).toBeNull();
  });

  it('never folds the party the page is about', () => {
    atViewportWidth(1280);
    const own = party('qgw8xxul', '0');
    const { container } = render(
      <ActivityRow activity={row([party('a1', '-100000000'), own])} focusLockHash={own.lockHash!} />
    );
    expect(container.querySelectorAll('[data-role="participant"]')).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /with no change/ })).toBeNull();
  });
});

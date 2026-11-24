import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { protocolActionNoteFacts, protocolActionNoteParts } from '@/components/activity-event-row';
import { ActivityRow, type ActivityRowData } from '@/components/activity/activity-row';
import { Dotted } from '@/components/ui/phone-row';
import type { ActivityProtocolAction } from '@/lib/api';
import { shortenHash } from '@/lib/shorten';
import exported from '@/__tests__/fixtures/fiber-activity-actions.json';
import { feedSamples } from '@/__tests__/msw/fixtures/home';
import { activityRead } from '@/__tests__/utils/activity-read';

/**
 * Re-sync round B, rule 5 (old lane C5 step 3 and H2): the API resolves each Fiber action's
 * channel when it reads the activity (`protocolActions[].fiberChannel`). A Fiber action with a
 * channel links to that channel's page; `channelId: null` is a Fiber commitment-lock cell no
 * channel tracked, and the row says so, naming the cell by its out point, which opens the cell's
 * page (`fiberChannel.cell`). Out points in the metadata are the indexer's `0x` + 36-byte key (tx
 * hash, then the index little-endian).
 */
const CHANNEL = `0xec1e7e74${'00'.repeat(24)}5a1d`;
const OTHER = `0x7e5e1d02${'00'.repeat(24)}b7c3`;
const outPoint = (seed: string) => `0x${seed.repeat(32)}00000000`;

function settlement(channelId: string | null, capacity = '49900000000'): ActivityProtocolAction {
  const seed = channelId === OTHER ? '62' : '61';
  return {
    protocol: 'fiber',
    protocolName: 'Fiber',
    action: 'settlement',
    metadata: { commitmentOutpoint: outPoint(seed), capacity },
    fiberChannel: { channelId, cell: { txHash: `0x${seed.repeat(32)}`, index: 0 } },
  };
}

function Note({ pa }: { pa: ActivityProtocolAction }) {
  return <Dotted parts={protocolActionNoteParts(pa, 'row', 'summary')} />;
}

/**
 * The API's own response (exported by `api_fiber::every_fiber_shape_reads_alike_over_a_live_and_a_bulk_store`):
 * a commitment cell no channel tracked, spent; two funding cells spent into one commitment output
 * (the first force closed, the second closed).
 */
const [exportedUntracked, exportedForceClose, exportedClose] =
  exported as unknown as ActivityProtocolAction[];

describe('a Fiber action’s channel (re-sync round B)', () => {
  it('links an action whose cell belongs to a channel to that channel', () => {
    render(<Note pa={settlement(CHANNEL)} />);
    expect(document.body).toHaveTextContent(`channel ${shortenHash(CHANNEL, 'row')} · 499 CKB`);
    expect(screen.getByRole('link', { name: shortenHash(CHANNEL, 'row') })).toHaveAttribute(
      'href',
      `/mainnet/fiber/channels/${CHANNEL}`
    );
  });

  it('says a cell that belongs to no channel is not part of any channel, naming the cell', () => {
    render(<Note pa={settlement(null)} />);
    const cell = `${shortenHash(`0x${'61'.repeat(32)}`, 'row')}:0`;
    expect(document.body).toHaveTextContent(
      `Fiber commitment-lock cell ${cell}, not part of any channel · 499 CKB`
    );
    const link = screen.getByRole('link', { name: cell });
    expect(link).toHaveAttribute('href', `/mainnet/cell/0x${'61'.repeat(32)}-0`);
    expect(link).toHaveAttribute('title', `0x${'61'.repeat(32)}:0`);
  });

  it('opens the cell of the API’s untracked settlement from its out point', () => {
    const { txHash, index } = exportedUntracked.fiberChannel!.cell;
    expect(exportedUntracked.fiberChannel!.channelId).toBeNull();
    render(<Note pa={exportedUntracked} />);
    const cell = `${shortenHash(txHash, 'row')}:${index}`;
    expect(document.body).toHaveTextContent(
      `Fiber commitment-lock cell ${cell}, not part of any channel · 300 CKB`
    );
    expect(screen.getByRole('link', { name: cell })).toHaveAttribute(
      'href',
      `/mainnet/cell/${txHash}-${index}`
    );
    expect(screen.getAllByRole('link')).toHaveLength(1);
  });

  it('names the channels of the API’s force close and close by its resolution', () => {
    for (const pa of [exportedForceClose, exportedClose]) {
      const channelId = pa.fiberChannel!.channelId!;
      const { unmount } = render(<Note pa={pa} />);
      expect(screen.getByRole('link', { name: shortenHash(channelId, 'row') })).toHaveAttribute(
        'href',
        `/mainnet/fiber/channels/${channelId}`
      );
      expect(screen.getAllByRole('link')).toHaveLength(1);
      unmount();
    }
  });

  it('refuses a Fiber action the API did not resolve', () => {
    const { fiberChannel: _, ...unresolved } = settlement(CHANNEL);
    expect(() => protocolActionNoteFacts(unresolved, 'row', 'summary')).toThrow(
      'fiber:settlement has no fiberChannel'
    );
  });

  it('keeps settlements of one amount in different channels apart in a row', () => {
    // The headline names the first action; the other two read alike but for their channel.
    const third = `0x3a9f0c11${'00'.repeat(24)}e402`;
    // the feed's Fiber close, its one action replaced by the three settlements (its parties kept)
    const activity: ActivityRowData = activityRead({
      ...feedSamples.fiberClose,
      protocolActions: [settlement(CHANNEL), settlement(OTHER), settlement(third)],
    });
    const { container } = render(<ActivityRow activity={activity} />);
    const row = container.querySelector('article') as HTMLElement;
    const links = within(row)
      .getAllByRole('link')
      .map((link) => link.getAttribute('href'))
      .filter((href) => href?.includes('/fiber/channels/'));
    expect(links).toEqual([
      `/mainnet/fiber/channels/${CHANNEL}`,
      `/mainnet/fiber/channels/${OTHER}`,
      `/mainnet/fiber/channels/${third}`,
    ]);
    expect(row).not.toHaveTextContent('×2');
  });
});

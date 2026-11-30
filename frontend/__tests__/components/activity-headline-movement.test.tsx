import { fullText } from '@/__tests__/utils/full-text';
import { render, screen } from '@/__tests__/utils/test-utils';
import {
  activityHeadline,
  protocolActionLabel,
  protocolActionNoteParts,
} from '@/components/activity-event-row';
import { runKey } from '@/lib/activity-runs';
import type { ReactNode } from 'react';

/** A note part's words (a string, or a node of strings). */
const textOf = (part: ReactNode): string => (typeof part === 'string' ? part : String(part));
import { ActivityRow } from '@/components/activity/activity-row';
import { feedSamples } from '@/__tests__/msw/fixtures/home';
import type { GlobalActivity } from '@/lib/api';
import { activityRead } from '@/__tests__/utils/activity-read';

/**
 * The mirror case of a line that opens with a mark (lane C6's fix round, S9): the last item of
 * every separated run on the row ends on its own words, never on a dot.
 */
function expectNoRunEndsOnAMark() {
  const runs = document.querySelectorAll('[data-dotted]');
  expect(runs.length).toBeGreaterThan(0);
  for (const run of runs) {
    const items = run.querySelectorAll('[data-dotted-item]');
    expect(items[items.length - 1].textContent!.trim()).not.toMatch(/[·–/]$/);
  }
}

it('distinguishes an exact object mint and burn from a transfer', () => {
  const activity = feedSamples.objectTransfer;
  const receiver = activity.participants.find((p) =>
    p.itemDeltas.some((d) => d.kind === 'object' && d.delta > 0)
  )!;
  const sender = activity.participants.find((p) =>
    p.itemDeltas.some((d) => d.kind === 'object' && d.delta < 0)
  )!;
  expect(activityHeadline(activityRead({ ...activity, participants: [receiver] }))).toBe(
    'Object mint'
  );
  expect(activityHeadline(activityRead({ ...activity, participants: [sender] }))).toBe(
    'Object burn'
  );
  expect(activityHeadline(activity)).toBe('Object transfer');
});
it('does not reinterpret a receiver-only display as a mint', () => {
  const activity = feedSamples.objectTransfer;
  const participant = activity.participants.find((p) =>
    p.itemDeltas.some((d) => d.kind === 'object' && d.delta > 0)
  )!;
  render(<ActivityRow activity={activity} mode="participant" participant={participant} />);
  expect(screen.getByText(fullText('Object transfer'))).toBeInTheDocument();
});
it('uses arbitrary-precision token net movement for supply-changing actions', () => {
  const activity: GlobalActivity = activityRead({
    ...feedSamples.tokenTransfer,
    participants: feedSamples.tokenTransfer.participants.map((p, i) => ({
      ...p,
      itemDeltas: [
        {
          kind: 'token',
          typeScriptHash: '0xtoken',
          delta: i === 0 ? '-900719925474099200000' : '900719925474099200001',
          symbol: 'TKN',
          decimals: 8,
        },
      ],
    })),
  });
  expect(activityHeadline(activity)).toBe('Token mint');
});

it.each([
  ['leap_to_btc', 'Leap to Bitcoin'],
  ['btc_time_locked', 'Bitcoin time lock'],
  ['leap_to_ckb', 'Leap to CKB'],
  ['transfer', 'Transfer'],
])('names RGB++ %s in plain language', (action, label) => {
  expect(
    protocolActionLabel({ protocol: 'rgbpp', protocolName: 'RGB++', action, metadata: {} })
  ).toBe(`RGB++ · ${label}`);
});
it('shows exact RGB++ Bitcoin evidence with the lock transition', () => {
  const activity = activityRead({
    ...feedSamples.tokenTransfer,
    protocolActions: [
      {
        protocol: 'rgbpp',
        protocolName: 'RGB++',
        action: 'leap_to_btc',
        metadata: { btcTxid: `0x${'a'.repeat(64)}`, outIndex: '2' },
      },
    ],
  });
  render(<ActivityRow activity={activity} />);
  expect(screen.getByText(fullText('RGB++ · Leap to Bitcoin'))).toBeInTheDocument();
  // re-pinned exactly (wave A's ask 5; lane C6's fix round, S9): the item closes with its dot, held
  // to its last character, and no run ends on a mark
  expect(screen.getByText(fullText('CKB lock → Bitcoin-controlled lock ·'))).toBeInTheDocument();
  expectNoRunEndsOnAMark();
  expect(screen.getByTitle(`0x${'a'.repeat(64)}`)).toHaveTextContent(':2');
});

it('interprets an uncommitted body without fabricated block evidence', () => {
  // re-pinned on purpose (lane feed, part 4): a body's interpretation reads its stated items
  // and, at the merge into resync/int, its parties' ids (a script call is read from their tags, C7)
  const {
    participants,
    protocolActions,
    typeCalls,
    lockCalls,
    isCellbase,
    items,
    participantCount,
    partyIds,
  } = feedSamples.objectTransfer;
  expect(
    activityHeadline({
      participants,
      protocolActions,
      typeCalls,
      lockCalls,
      isCellbase,
      items,
      participantCount,
      partyIds,
    })
  ).toBe('Object transfer');
});

it('names a .cell ring_relink as the ring pointer it changed, without throwing', () => {
  const ringRelink = {
    protocol: 'dotcell',
    protocolName: '.cell',
    action: 'ring_relink',
    metadata: { label: 'apt', name: 'apt.cell', id: '0x' + 'a7'.repeat(20), changes: ['next'] },
  };
  // re-pinned on purpose (the page-phase review's NOTE 6): the name is a fact of the action, not
  // what was done, so the label (the row's title, which the fold compares) carries none; the
  // note says it ("for apt.cell"). It read ".cell · ring pointer changed for apt.cell".
  // re-pinned on purpose (polish lane L, 6.2): the action in the boards' voice, the vocabulary's
  expect(protocolActionLabel(ringRelink)).toBe('.cell · Ring pointer changed');
  expect(protocolActionNoteParts(ringRelink, 'row', 'summary').map(textOf)).toEqual([
    'for apt.cell',
  ]);
  // A ring_relink names no participants and moves no items; it labels on its own.
  expect(protocolActionLabel({ ...ringRelink, metadata: { changes: ['next'] } })).toBe(
    '.cell · Ring pointer changed'
  );
  expect(
    protocolActionNoteParts({ ...ringRelink, metadata: { changes: ['next'] } }, 'row', 'summary')
  ).toEqual([]);
  // two relinks of two names did one thing: one title, so a feed folds them
  expect(
    runKey({
      title: protocolActionLabel(ringRelink),
      txHash: '0x01',
      blockNumber: 1,
      isCellbase: false,
      protocolActions: [ringRelink],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [],
      parties: [],
      tokens: null,
    })
  ).toBe(
    runKey({
      title: protocolActionLabel({
        ...ringRelink,
        metadata: { name: 'bob.cell', changes: ['next'] },
      }),
      txHash: '0x02',
      blockNumber: 2,
      isCellbase: false,
      protocolActions: [ringRelink],
      typeCalls: [],
      lockCalls: [],
      recognizedTypes: [],
      parties: [],
      tokens: null,
    })
  );
});

// polish lane L's fix round (READ-L L2): a .bit action in the global feed takes the vocabulary's
// word, the one its item's own feed says (it printed the raw action, ".bit · confirm proposal",
// beside "Registered"); a DAS action the vocabulary has no word for is said verbatim, as there
it('names a .bit action in the vocabulary’s words, an unknown DAS action verbatim', () => {
  const dotbit = (action: string) => ({
    protocol: 'dotbit',
    protocolName: '.bit',
    action,
    metadata: {},
  });
  expect(protocolActionLabel(dotbit('confirm_proposal'))).toBe('.bit · Registered');
  expect(protocolActionLabel(dotbit('recycle_expired_account'))).toBe('.bit · Recycled');
  expect(protocolActionLabel(dotbit('transfer_account'))).toBe('.bit · Transferred');
  expect(protocolActionLabel(dotbit('lock_account_for_cross_chain'))).toBe(
    '.bit · lock account for cross chain'
  );
});
it('shows a register beside the ring_relink it caused in one transaction', () => {
  const activity: GlobalActivity = activityRead<GlobalActivity>({
    ...feedSamples.tokenTransfer,
    recognizedTypes: [],
    participants: feedSamples.tokenTransfer.participants.map((p) => ({ ...p, itemDeltas: [] })),
    typeCalls: [],
    protocolActions: [
      {
        protocol: 'dotcell',
        protocolName: '.cell',
        action: 'register',
        metadata: { label: 'ckb', name: 'ckb.cell', id: '0x' + 'cc'.repeat(20) },
      },
      {
        protocol: 'dotcell',
        protocolName: '.cell',
        action: 'ring_relink',
        metadata: { label: 'apt', name: 'apt.cell', id: '0x' + 'a7'.repeat(20), changes: ['next'] },
      },
    ],
  });
  render(<ActivityRow activity={activity} />);
  expect(screen.getByText(fullText('.cell · Registered'))).toBeInTheDocument();
  // re-pinned on purpose (NOTE 6): the name in the action's note, not its label
  // re-pinned (polish 2026-11-26, 4.5): the separator dot is one unit with the word after it
  // (`· ring`), so the words stand in two elements; the row reads them as one line
  expect(screen.getByRole('article')).toHaveTextContent('.cell · Ring pointer changed');
  // re-pinned exactly (wave A's ask 5; lane C6's fix round, S9): the item closes with its dot, held
  // to its last character, and no run ends on a mark
  expect(screen.getByText(fullText('for apt.cell ·'))).toBeInTheDocument();
  expectNoRunEndsOnAMark();
  expect(screen.queryByTestId('activity-read-error')).not.toBeInTheDocument();
});

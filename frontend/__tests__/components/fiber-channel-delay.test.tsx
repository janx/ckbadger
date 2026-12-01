import { fullText } from '@/__tests__/utils/full-text';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { FiberChannelBoard } from '@/components/fiber/fiber-channel-board';
import { FiberChannelTimeline } from '@/components/fiber/fiber-channel-timeline';
import type { FiberChannelDetail, FiberChannelEvidence } from '@/lib/api';
import blockDetail from '@/__tests__/fixtures/fiber-delay-block-detail.json';
import blockEvidence from '@/__tests__/fixtures/fiber-delay-block-evidence.json';
import notEpochEvidence from '@/__tests__/fixtures/fiber-first-settlement-not-epoch-evidence.json';
import p2wshDetail from '@/__tests__/fixtures/fiber-p2wsh-detail.json';
import p2wshEvidence from '@/__tests__/fixtures/fiber-p2wsh-evidence.json';
import epochDetail from '@/__tests__/fixtures/fiber-force-closed.json';
import openChannel from '@/__tests__/fixtures/fiber-open.json';
import cellbaseDetail from '@/__tests__/fixtures/fiber-cellbase-detail.json';
import cellbaseEvidence from '@/__tests__/fixtures/fiber-cellbase-evidence.json';

// The steps are drawn by FiberChannelStep; here only what each step's box says matters.
// The steps' reads are the step's, mocked away with it: the board's wait for them (polish
// 2026-11-26, lane A follow-up C) has nothing to wait for here, so it draws at once.
vi.mock('@/components/fiber/fiber-channel-step', () => ({
  stepTransactionQuery: (txHash: string) => ({
    queryKey: ['test-step-transaction', txHash],
    queryFn: async () => null,
    enabled: false,
  }),
  stepLookupQuery: (_tx: unknown, txHash: string) => ({
    queryKey: ['test-step-lookup', txHash],
    queryFn: async () => ({}),
    enabled: false,
  }),
  FiberChannelStep: (props: {
    n: number;
    title: string;
    box: { head: string; lines: React.ReactNode[] };
  }) => (
    <div data-testid={`step-${props.n}`}>
      {props.n} · {props.title} | {props.box.head}
      {props.box.lines.map((line, i) => (
        <span key={i}> / {line}</span>
      ))}
    </div>
  ),
}));

/**
 * Re-sync round B, rule 5 (old lane C5, plan rvom D3). The fixtures are the API's own answers (exported by
 * `crates/api/tests/api_fiber.rs`): a 36-byte daric commitment whose delay is 42, an absolute block
 * number; a 57-byte first settlement whose delay is a relative block number; a testnet P2WSH
 * commitment, whose delay is in its witness script.
 */
const block = blockDetail as FiberChannelDetail;
const p2wsh = p2wshDetail as FiberChannelDetail;
const RESERVED = '11601272640106397702'; // 0xa100000000000006: reserved bit 56 set
const reserved: FiberChannelDetail = {
  ...block,
  delayEpoch: RESERVED,
  delaySince: { raw: RESERVED, relative: true, metric: 'epoch', value: '6+0/1', valid: false },
};
const notEpoch = notEpochEvidence as FiberChannelEvidence;
const notEpochChannel: FiberChannelDetail = {
  ...block,
  delayEpoch: notEpoch.currentCommitment!.delayEpoch,
  delaySince: notEpoch.currentCommitment!.delaySince,
};
/** A force-closed channel as the settlement leaves it. */
function settledOf(channel: FiberChannelDetail): FiberChannelDetail {
  const settle = `0x${'9a'.repeat(32)}`;
  return {
    ...channel,
    state: 'settled',
    settlementTxHash: settle,
    settlementBlock: 3,
    settlementTimestamp: String(Number(channel.closeTimestamp) + 600_000),
    timeline: [
      ...channel.timeline,
      {
        event: 'settlement',
        txHash: settle,
        blockNumber: 3,
        timestamp: String(Number(channel.closeTimestamp) + 600_000),
      },
    ],
  };
}

const tier2 = (container: HTMLElement) => container.querySelector('[data-tier="2"]') as HTMLElement;
const lede = () =>
  within(screen.getByRole('region', { name: 'Fiber channel' })).getByText(
    fullText(/^Force-closed /)
  );

describe('Fiber channel board: every delay the chain can carry (re-sync round B)', () => {
  beforeEach(() => {
    // tier 2 reads each stage's transaction for its witness sizes; none is needed here
    server.use(
      http.get('/api/:network/v1/transactions/:hash/detail', () =>
        HttpResponse.json({ error: 'not_found' }, { status: 404 })
      )
    );
  });

  it('an absolute block-number delay: said as the since it is, no wait claimed', () => {
    const { container } = render(
      <FiberChannelBoard channel={block} evidence={blockEvidence as FiberChannelEvidence} />
    );
    expect(lede()).toHaveTextContent(
      /^Force-closed 10m after it opened; payout wait not computed\.$/
    );
    expect(lede().textContent!.length).toBeLessThanOrEqual(67);
    const words = tier2(container);
    // Re-pinned on purpose (round 2, R6): the API's channel has one observed party, so the summary
    // says what happened to the funding cell and no more (it said "one side closed it without a
    // joint signature: the commitment carries the last agreed split"); the two-party wording of a
    // delay that is not a relative epoch is held below.
    expect(within(words).getByTestId('channel-summary')).toHaveTextContent(
      /10m later its funding cell was spent into a commitment cell\.$/
    );
    expect(words).toHaveTextContent(
      'A force close moves the funding cell to a commitment lock, so the other side can answer with a newer state. Its delay (absolute · block #42) is not a relative epoch, so the wait is not computed here.'
    );
    expect(screen.getByTestId('step-2')).toHaveTextContent(
      '2 · Force close | → settlement, not yet / the wait is not computed: its delay is not a relative epoch'
    );
    expect(screen.getByText(fullText('Delay · 8 bytes, LE')).nextElementSibling).toHaveTextContent(
      '0x2a00000000000000 = 0x000000000000002a · absolute · block #42'
    );
    // the daric layout carries no flag: its rule is still the legacy one
    expect(
      screen.getByText('Legacy 36-byte form: the deployed delay rule is not asserted here.')
    ).toBeInTheDocument();
    // no wait counted in epochs anywhere (stage epochs, "at epoch …", are positions, not a wait)
    expect(document.body).not.toHaveTextContent(/\d epochs?\b/);
  });

  it('two observed parties and a delay that is not a relative epoch: who acted, no wait named', () => {
    // the parties of the API's open channel fixture over the block-delay channel (round 2, R6:
    // the page says who acted only for two observed parties)
    const two: FiberChannelDetail = {
      ...block,
      observedParties: (openChannel as FiberChannelDetail).observedParties,
    };
    expect(two.observedParties).toHaveLength(2);
    const { container, unmount } = render(<FiberChannelBoard channel={two} />);
    expect(within(tier2(container)).getByTestId('channel-summary')).toHaveTextContent(
      /10m later one side closed it without a joint signature: the commitment carries the last agreed split\.$/
    );
    unmount();
    const settled = render(<FiberChannelBoard channel={settledOf(two)} />);
    expect(within(tier2(settled.container)).getByTestId('channel-summary')).toHaveTextContent(
      /10m later the channel was closed without a joint signature: the commitment carried the last agreed split, and the settlement paid it out\.$/
    );
  });

  it('a delay CKB rejects (reserved bits set): said to be no valid since', () => {
    const { container } = render(<FiberChannelBoard channel={reserved} />);
    expect(tier2(container)).toHaveTextContent(
      'Its delay is not a valid since value, so the wait is not computed here.'
    );
    expect(lede()).toHaveTextContent('payout wait not computed.');
    expect(screen.getByTestId('step-2')).toHaveTextContent(
      'the wait is not computed: its delay is not a valid since'
    );
  });

  it('a first settlement whose delay is not a relative epoch: its rule claims no readiness', () => {
    render(<FiberChannelBoard channel={notEpochChannel} evidence={notEpoch} />);
    expect(screen.getByText('delay rule').nextElementSibling).toHaveTextContent(
      'First settlement delay: not a relative epoch, so whether it is met is not computed.'
    );
    expect(screen.getByText(fullText('Delay · 8 bytes, LE')).nextElementSibling).toHaveTextContent(
      '0x6400000000000080 = 0x8000000000000064 · relative · 100 blocks'
    );
    expect(screen.queryByText(/earliest payout/)).toBeNull();
    expect(screen.queryByText(/ready at epoch/)).toBeNull();
  });

  it('a settled channel whose delay is not a relative epoch: settled, with no wait named', () => {
    const { container } = render(<FiberChannelBoard channel={settledOf(block)} />);
    expect(lede()).toHaveTextContent(/^Force-closed 10m after it opened, then settled\.$/);
    // Re-pinned on purpose (round 2, R6): one observed party (it said "the channel was closed
    // without a joint signature: … and the settlement paid it out"); two are held below.
    expect(within(tier2(container)).getByTestId('channel-summary')).toHaveTextContent(
      /10m later its funding cell was spent into a commitment cell, and the settlement spent that cell\.$/
    );
    expect(screen.getByTestId('step-2')).toHaveTextContent(
      '2 · Force close | → step 3 / the commitment lock lets the latest state / be challenged before payout'
    );
  });

  it('a testnet P2WSH commitment: the witness-script hash, and a delay not on chain until spent', () => {
    const { container } = render(
      <FiberChannelBoard channel={p2wsh} evidence={p2wshEvidence as FiberChannelEvidence} />
    );
    expect(lede()).toHaveTextContent(
      /^Force-closed 10m after it opened; delay hidden until spent\.$/
    );
    expect(tier2(container)).toHaveTextContent(
      'Its delay is in the witness script, which the chain shows only when the commitment cell is spent, so the wait is not computed here.'
    );
    expect(screen.getByTestId('step-2')).toHaveTextContent(
      'the wait is not computed: its delay is in the witness script'
    );
    // a held mark's no-break space read as the space it draws (wave A's ask 5: `Separator`)
    const drawn = (el: Element | null | undefined) => el?.textContent?.replace(/\u00a0/g, ' ');
    const head = screen.getByText((_, element) =>
      Boolean(
        drawn(element)?.startsWith('Fiber Commitment Lock · args') &&
        element!.children.length > 0 &&
        !drawn(element!.parentElement)?.startsWith('Fiber Commitment Lock · args')
      )
    );
    expect(head).toHaveTextContent('Fiber Commitment Lock · args, 20 bytes · p2wsh20');
    expect(
      screen.getByText(fullText('Witness script hash · 20')).nextElementSibling
    ).toHaveTextContent(`0x${'77'.repeat(20)}`);
    expect(screen.getByText('Delay').nextElementSibling).toHaveTextContent(
      'in the witness script, which the chain shows only when the cell is spent'
    );
    for (const absent of ['Pubkey hash · 20', 'Delay · 8 bytes, LE', 'Version · exact u64'])
      expect(screen.queryByText(absent)).toBeNull();
    expect(screen.getByText('delay rule').nextElementSibling).toHaveTextContent(
      'P2WSH commitment: the delay is in the witness script, so whether it is met is not computed.'
    );
    // the current commitment's out point is its own /cell link
    const commitment = p2wshEvidence.currentCommitment;
    expect(
      screen.getByRole('link', { name: `${commitment.txHash}:${commitment.outputIndex}` })
    ).toHaveAttribute('href', `/mainnet/cell/${commitment.txHash}-${commitment.outputIndex}`);
  });

  it('a P2WSH channel before its evidence loads: the same words from the channel alone', () => {
    const { container } = render(<FiberChannelBoard channel={p2wsh} />);
    expect(lede()).toHaveTextContent('delay hidden until spent.');
    expect(tier2(container)).toHaveTextContent('Its delay is in the witness script');
  });

  it('a channel with no observed party: the pair says so, the page draws', () => {
    // The API's force-closed fixture: a relative-epoch delay and no party outside the Fiber locks.
    const none = epochDetail as FiberChannelDetail;
    expect(none.observedParties).toEqual([]);
    render(<FiberChannelBoard channel={none} />);
    expect(screen.getByTestId('channel-pair')).toHaveTextContent(/^no observed party$/);
    // (the section's name since polish lane F6, F6-1; with no observed party it is not drawn)
    expect(screen.queryByRole('heading', { name: 'In and out of the channel' })).toBeNull();
    expect(screen.queryByRole('heading', { name: /inside the channel/i })).toBeNull();
    expect(screen.getByTestId('step-1')).toHaveTextContent('1 · Open');
  });

  it('refuses a channel whose delay fields contradict each other', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(
        <FiberChannelBoard
          channel={{ ...block, delayEpochDecoded: epochDetail.delayEpochDecoded }}
        />
      )
    ).toThrow('has both');
    vi.mocked(console.error).mockRestore();
  });
});

describe('Fiber channel timeline: every delay the chain can carry (re-sync round B)', () => {
  it('a force close whose delay is not a relative epoch waits with the wait not computed', () => {
    render(<FiberChannelTimeline channel={block} />);
    expect(screen.getByText(fullText('not settled · wait not computed'))).toBeInTheDocument();
  });

  it('a settled channel whose delay is not a relative epoch names no wait', () => {
    const { container } = render(<FiberChannelTimeline channel={settledOf(reserved)} />);
    expect(container.querySelector('svg')).toHaveAttribute(
      'aria-label',
      'Opened, force-closed 10m later, then settled'
    );
    expect(screen.getByText(fullText('settled · wait not computed'))).toBeInTheDocument();
  });

  it('a P2WSH force close: its delay in the witness script, waiting or settled', () => {
    const { unmount } = render(<FiberChannelTimeline channel={p2wsh} />);
    expect(screen.getByText(fullText('not settled · delay in witness'))).toBeInTheDocument();
    unmount();
    render(<FiberChannelTimeline channel={settledOf(p2wsh)} />);
    expect(screen.getByText(fullText('settled · delay in witness'))).toBeInTheDocument();
  });

  it('a channel with no observed party draws its points', () => {
    // the API's force-closed fixture: no party outside the Fiber locks
    const none = epochDetail as FiberChannelDetail;
    expect(none.participants).toEqual([]);
    const { container } = render(<FiberChannelTimeline channel={none} />);
    expect(container.querySelectorAll('[data-point]')).toHaveLength(2);
  });
});

/**
 * Re-sync round B, round 2 (R4): a channel a miner opened in a cellbase, as the API serves it
 * (exported by `api_fiber::every_fiber_shape_reads_alike_over_a_live_and_a_bulk_store`). Each
 * stage's fee is its transaction's one fee, the one the indexer stored: a cellbase's is 0, and the
 * line says why there is none; the close's is the stored fee.
 */
describe('Fiber channel board: a stage’s fee is its transaction’s fee (round 2, R4)', () => {
  beforeEach(() => {
    server.use(
      http.get('/api/:network/v1/transactions/:hash/detail', () =>
        HttpResponse.json({ error: 'not_found' }, { status: 404 })
      )
    );
  });

  it('a cellbase opening: no fee, and why; the close: its stored fee', () => {
    const evidence = cellbaseEvidence as FiberChannelEvidence;
    expect(evidence.stages.map((stage) => [stage.stage, stage.fee, stage.feeSource])).toEqual([
      ['opening', '0', 'cellbase'],
      ['close', '100000000', 'channel_only'],
    ]);
    render(
      <FiberChannelBoard channel={cellbaseDetail as FiberChannelDetail} evidence={evidence} />
    );
    const witnesses = screen
      .getByRole('heading', { name: 'Witnesses and timing' })
      .closest('section') as HTMLElement;
    expect(witnesses).toHaveTextContent(
      'no fee: a cellbase spends no cell, and its outputs are the block reward'
    );
    expect(witnesses).toHaveTextContent('fee 100,000,000 shannons, out of the channel');
    expect(witnesses).not.toHaveTextContent('fee 0 shannons');
  });
});

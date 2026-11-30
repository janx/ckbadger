import { beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '../msw/server';
import { render, screen, within } from '../utils/test-utils';
import { FiberChannelBoard, formatEpochDelay } from '@/components/fiber/fiber-channel-board';
import { expectPrompt } from '../utils/prompt-heading';
import forceClosed from '../fixtures/fiber-force-closed.json';
import type { FiberChannelDetail, FiberChannelEvidence } from '@/lib/api';
import producerDetail from '../fixtures/fiber-open-detail.json';
import producerEvidence from '../fixtures/fiber-evidence-open.json';
import c07e from '../fixtures/fiber-channel-c07e.json';
import twoParties from '../fixtures/fiber-open.json';
import { fullText, withoutClosingMark } from '@/__tests__/utils/full-text';
import { MEASURE_CHARS } from '@/lib/type-metrics';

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
    txHash: string;
    epoch?: string;
    consumes?: { txHash: string; index: number; role: string };
    carries?: { index: number; role: string };
    box: { head: string; lines: React.ReactNode[] };
  }) => (
    <div
      data-testid={`step-${props.n}`}
      data-epoch={props.epoch ?? ''}
      data-consumes={props.consumes ? `${props.consumes.txHash}:${props.consumes.index}` : ''}
      data-carries={props.carries ? String(props.carries.index) : ''}
    >
      {props.n} · {props.title} {props.txHash} | {props.box.head}
      {props.box.lines.map((line, i) => (
        <span key={i}> / {line}</span>
      ))}
    </div>
  ),
}));

const channel = c07e.channel as FiberChannelDetail;
const evidence = c07e.evidence as FiberChannelEvidence;

const waitingEvidence: FiberChannelEvidence = {
  channelId: forceClosed.channelId,
  funding: {
    txHash: forceClosed.fundingTxHash,
    outputIndex: 0,
    blockNumber: 10,
    capacity: forceClosed.capacity,
    lockCodeHash: `0x${'11'.repeat(32)}`,
    lockHashType: 'type',
    lockArgs: `0x${'22'.repeat(20)}`,
    isLive: false,
    consumedByTx: forceClosed.closeTxHash,
  },
  currentCommitment: {
    txHash: `0x${'55'.repeat(32)}`,
    outputIndex: 1,
    blockNumber: 25,
    capacity: forceClosed.capacity,
    lockCodeHash: `0x${'33'.repeat(32)}`,
    lockHashType: 'type',
    lockArgs: `0x${'44'.repeat(57)}`,
    isLive: true,
    consumedByTx: null,
    pubkeyHash: `0x${'44'.repeat(20)}`,
    witnessScriptHash: null,
    delayEpoch: forceClosed.delayEpoch!,
    delayEpochDecoded: forceClosed.delayEpochDecoded!,
    delaySince: null,
    version: '9007199254740993',
    settlementHash: `0x${'66'.repeat(20)}`,
    settlementFlag: 1,
    lockFormat: 'full57',
    epochLock: 'subsequentSettlementNoReappliedDelay',
    readyEpoch: null,
    epochLockMetAtTip: null,
    tipEpoch: '120+1/3',
  },
  openingPartyFlows: [],
  stages: [
    {
      stage: 'currentCommitment',
      txHash: `0x${'55'.repeat(32)}`,
      blockNumber: 25,
      timestamp: '1700000200000',
      inputs: 1,
      outputs: 2,
      witnessCount: 1,
      epoch: '120+0/3',
      fee: '1000',
      channelInput: forceClosed.capacity,
      feeSource: 'channel_only',
      partyFlows: [],
    },
  ],
  settlementOutputs: [],
};

describe('FiberChannelBoard', () => {
  // tier 2 reads each stage's own transaction for its witness sizes
  beforeEach(() => {
    const txs = c07e.transactions as Record<string, Record<string, unknown>>;
    server.use(
      http.get('/api/:network/v1/transactions/:hash/detail', ({ params }) =>
        txs[String(params.hash)]
          ? HttpResponse.json(txs[String(params.hash)])
          : HttpResponse.json({ error: 'not_found' }, { status: 404 })
      )
    );
  });

  it('opens with a hero: title and state, the id, one short lede, the capacity as its display figure with the pair beside it (F2, R13)', () => {
    render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const hero = screen.getByRole('region', { name: 'Fiber channel' });
    expect(within(hero).getByRole('heading', { level: 1, name: 'Fiber channel' })).toHaveClass(
      'text-entity'
    );
    expect(within(hero).getByText(fullText('force-closed · settled'))).toBeInTheDocument();
    // Re-pinned on purpose (lane P4, review fiber-channel: "the full channel id at 11 px dim under
    // the title"): an id is a value, so the id line reads in the reading ink at the small step, set
    // in the head's designed lines (HeadId: one line where it fits, else the two halves, 0x and 32
    // digits over 32), with the head's copy after it. It was a quiet paragraph broken anywhere on
    // the measure (w-fit, max-w-measure, text-text-dim).
    const idLine = within(hero).getByTestId('channel-id');
    expect(idLine).toHaveClass('text-small', 'text-text');
    expect(idLine).not.toHaveClass('text-text-dim');
    expect(idLine.querySelector('[data-head-id]')).toHaveAttribute('title', channel.channelId);
    expect(idLine).toHaveTextContent(channel.channelId);
    expect(within(idLine).getByRole('button', { name: 'copy channel id' })).toBeInTheDocument();
    expect(within(hero).getByText('capacity')).toHaveClass('w-fit');
    // R13: one lede, dim, ≤ 90 characters — the channel's story in one line
    const lede = within(hero).getByText(
      'Force-closed 8d 3h after it opened; settled after 6 epochs.'
    );
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[560px])
    // re-pinned with readability R3 / R4 (lane B7): a lede is a sentence that explains, the
    // reading ink (was text-text-dim)
    expect(lede).toHaveClass('text-body', 'text-text', 'max-w-measure');
    // one line of the measure with room to spare, as the DAO page's lede: at most 67 characters,
    // where the measure holds MEASURE_CHARS, 76, at the body step (it said 560 px, 8.3 px a
    // character at 13 px)
    expect(lede.textContent!.length).toBeLessThanOrEqual(67);
    // the display figure: the channel's capacity, bright (R4, R11), one run; the page's one exact
    // amount (re-pinned on purpose, lane Y, Y1; board 5, ask 2, ruled as recommended: "Fiber
    // channel 留通道容量"; it was the summary form, readability R5, and before it the padded
    // "1,062.00000000"): this one is whole CKB, so exact writes no point
    const capacity = within(hero).getByText(
      (_, el) => el?.getAttribute('data-role') === 'capacity'
    );
    expect(capacity).toHaveTextContent(/^1,062 CKB$/);
    expect(capacity.querySelector('[data-ckb-amount]')).toHaveAttribute('data-form', 'exact');
    expect(capacity).toHaveClass('text-index', 'sm:text-display', 'text-text-bright');
    expect(capacity.querySelector('.text-hero')).toBeNull();
    // the pair on the figure's baseline row, each party at the row size (R9, re-pinned: 4…8)
    const pair = screen.getByTestId('channel-pair');
    expect(pair.parentElement).toHaveClass('flex', 'items-baseline', 'justify-between');
    expect(pair.parentElement!.contains(capacity)).toBe(true);
    expect(within(pair).getByRole('link', { name: 'ckb1…7sppedrr' })).toBeInTheDocument();
    expect(within(pair).getByRole('link', { name: 'ckb1…rc5eyy6y' })).toBeInTheDocument();
    // no raw four-cell developer strip in tier 1 and no "0 d" durations
    expect(screen.queryByText('Funding cell capacity')).toBeNull();
    expect(screen.queryByText(/\b0 d\b/)).toBeNull();
  });

  // Lane Y (Y1; board 5, ask 2, ruled as recommended; R5 and the plan's ruling 4): the channel's
  // capacity is the page's one exact amount in tier 1, every digit on chain where a phone can read
  // it; the parties' figures (the split, the opening flows) stay summary, each exact in its title.
  it('writes the capacity exact, the one exact amount of tier 1, every other figure summary (lane Y, Y1)', () => {
    const odd = { ...channel, capacity: '106200000569' };
    const { container } = render(<FiberChannelBoard channel={odd} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const exact = Array.from(tier1.querySelectorAll('[data-ckb-amount][data-form="exact"]'));
    expect(exact).toHaveLength(1);
    expect(exact[0].closest('[data-role="capacity"]')).not.toBeNull();
    expect(exact[0]).toHaveTextContent(/^1,062\.00000569 CKB$/);
    expect(exact[0]).not.toHaveAttribute('title');
    const others = Array.from(tier1.querySelectorAll('[data-ckb-amount]')).filter(
      (el) => !exact.includes(el)
    );
    expect(others.length).toBeGreaterThan(2);
    for (const el of others) expect(el).toHaveAttribute('data-form', 'summary');
  });

  it('moves the full story and the fee caveat to tier 2, every sentence kept (F2)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(container.querySelector('#evidence')!.contains(tier2)).toBe(true);
    const summary = within(tier2).getByTestId('channel-summary');
    // Material pass v2 leftovers: the story is set in the shared tier-2 Prose piece (.prose-tier2:
    // 13 px on a 1.7 line, 64 characters, dim), not by a body class on each paragraph.
    expect(summary.closest('[data-prose]')).toHaveClass('prose-tier2');
    expect(summary).not.toHaveClass('text-body', 'text-text-dim');
    // Re-pinned on purpose (lane P4, readability R5: a sentence takes the summary form, its exact
    // value in its title; it was "1,000.00000569" and "62.00000351", the column form in prose)
    expect(summary).toHaveTextContent(
      'ckb1…7sppedrr put 1,000 CKB net into the opening transaction and ckb1…rc5eyy6y 62 CKB.'
    );
    expect(
      Array.from(summary.querySelectorAll('[data-ckb-amount]')).map((el) =>
        el.getAttribute('title')
      )
    ).toEqual(['1,000.00000569 CKB', '62.00000351 CKB']);
    expect(summary).toHaveTextContent(
      '8d 3h later the channel was closed without a joint signature: the commitment carried the last agreed split, and after a wait of 6 epochs the settlement paid it out.'
    );
    expect(tier2).toHaveTextContent(
      'The chain never sees a Fiber payment, only the split when the channel opens and the split when it closes. Both splits include fees, and the chain does not say which side paid them, so the amount that changed sides is not shown.'
    );
    expect(tier1).not.toHaveTextContent(/net into the opening transaction/);
    expect(tier1).not.toHaveTextContent(/the chain does not say which side paid them/);
    // the words share the right column with the witnesses, beside the locks (page height)
    const words = within(tier2).getByRole('heading', { name: 'The channel, in words' });
    const witnesses = within(tier2).getByRole('heading', { name: 'Witnesses and timing' });
    const locks = within(tier2).getByRole('heading', { name: 'The two locks' });
    const column = (h: HTMLElement) => h.closest('[data-column]');
    expect(column(words)).toBe(column(witnesses));
    expect(column(words)).not.toBe(column(locks));
    // (the tier-1 prose budget is checked on the page with the real step diagrams)
  });

  it('keeps the story in tier 2 while the evidence is still loading', () => {
    const { container } = render(<FiberChannelBoard channel={channel} />);
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(within(tier2).getByTestId('channel-summary')).toHaveTextContent(
      /^8d 3h later the channel was closed without a joint signature/
    );
  });

  it('draws what each side put in at open as one split bar (FF-C3)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    // re-pinned on purpose (polish lane F6, F6-1; board 12, ask 6 (5); the closing review's B7):
    // the section is named for what it shows, the CKB each party put into the channel and got
    // back out of it (it read "What moved inside the channel", under a lede that says the
    // payments inside never touch the chain)
    expect(screen.getByRole('heading', { name: 'In and out of the channel' })).toHaveClass(
      'text-section'
    );
    expect(screen.queryByRole('heading', { name: /inside the channel/i })).toBeNull();
    const bar = container.querySelector('[data-split="left"]') as HTMLElement;
    expect(parseFloat(bar.style.width)).toBeGreaterThan(94);
    // re-pinned on purpose (lane Y, Y2; B7): the note names its stage and what its figures are,
    // no more: the day it opened is the timeline's ("opened #… · 2025-03-06"), and that the fee is
    // in the net input is the opening transaction's caption's (it read "at open, 2025-03-06 · net
    // input to the opening transaction, its fee included")
    const note = bar.closest('[data-split-bar]')!.lastElementChild!;
    expect(note).toHaveTextContent(/^at open · net input to the opening transaction$/);
  });

  it('draws the split at the close beside the split at open, from the stages’ party flows (FF-C3)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const bars = container.querySelectorAll('[data-split="left"]');
    expect(bars).toHaveLength(2);
    const close = bars[1].closest('[data-split-bar]') as HTMLElement;
    // re-pinned on purpose (polish lane L, 6.1): the summary form, each exact in its title
    expect(
      Array.from(close.querySelectorAll('[data-ckb-amount]')).map((el) => el.textContent)
    ).toEqual(['899.99 CKB', '161.99 CKB']);
    // re-pinned on purpose (lane Y, Y2): the close's day is the timeline's (it read "at the close,
    // 2025-03-15 · …")
    expect(close.lastElementChild).toHaveTextContent(
      /^at the close · net received in the settlement transaction, payout and change alike$/
    );
    // evidence first: the bars; re-pinned on purpose (polish lane H fix round, READ-F F10): the
    // caption, the page's one statement that payments are off chain, stands under the timeline,
    // which every channel draws (under the splits it was missing where no split could be drawn)
    const section = screen.getByRole('heading', { name: 'In and out of the channel' })
      .parentElement!.parentElement!;
    expect(section.querySelector('p[data-role="caption"]')).toBeNull();
    const onChain = screen.getByRole('heading', { name: /^On chain/ }).parentElement!
      .parentElement!;
    const caption = onChain.querySelector('p[data-role="caption"]')!;
    // re-pinned with the measure (lane B7, the fix round): one line of 74 characters (it said "at
    // the open and at the close", 77, and wrapped)
    expect(caption).toHaveTextContent(
      'The chain sees no Fiber payment, only the split at the open and the close.'
    );
    // re-pinned with readability R4 (lane B7): on the measure, 76 characters (was max-w-[640px])
    expect(caption).toHaveClass('text-body', 'max-w-measure');
    // one line of the measure: MEASURE_CHARS, 76 characters at the body step's 8.4 px a
    // glyph (it was length × 8 ≤ 640, which let 77 to 80 characters through)
    expect(caption.textContent!.length).toBeLessThanOrEqual(MEASURE_CHARS);
    expect(close.compareDocumentPosition(caption) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('dates every step by its epoch and says what each side received at the end (FF-C4)', () => {
    render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    expect(screen.getByTestId('step-1')).toHaveAttribute('data-epoch', '11590+1185/1305');
    expect(screen.getByTestId('step-2')).toHaveAttribute('data-epoch', '11639+836/1434');
    expect(screen.getByTestId('step-3')).toHaveAttribute('data-epoch', '11645+1005/1710');
    // Re-pinned on purpose (lane P4, readability R5: a step's box line is a sentence, the summary
    // form with the exact value in its title; it was the column form, "899.99998733")
    expect(screen.getByTestId('step-3')).toHaveTextContent('ppedrr received 899.99 CKB net');
    expect(screen.getByTestId('step-3')).toHaveTextContent('5eyy6y received 161.99 CKB net');
  });

  it('times the wait in tier 2 from the stages’ epochs and says where each fee came from (FF-C5)', () => {
    render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    expect(screen.getByText('the wait').nextElementSibling).toHaveTextContent(
      'commitment at epoch 11,639 · 836 / 1,434 · settled at epoch 11,645 · 1,005 / 1,710'
    );
    expect(screen.getByText('force close').nextElementSibling).toHaveTextContent(
      'fee 455 shannons, out of the channel'
    );
  });

  it('tells the chain story in three steps: timeline, then open → force close → settle (FF-C4)', () => {
    render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    // Phase 5 (D14): on chain, run on its steps.
    expectPrompt(
      screen.getByRole('heading', { name: 'On chain three steps' }),
      'On chain',
      'three steps'
    );
    expect(
      screen.getByRole('img', { name: /^Opened, force-closed 8d 3h later/ })
    ).toBeInTheDocument();
    expect(screen.getByTestId('step-1')).toHaveTextContent(
      `1 · Open ${channel.fundingTxHash} | → step 2, 8d 3h later`
    );
    expect(screen.getByTestId('step-1')).toHaveAttribute('data-carries', '0');
    expect(screen.getByTestId('step-2')).toHaveTextContent(
      `2 · Force close ${channel.closeTxHash} | → step 3, after 6 epochs`
    );
    expect(screen.getByTestId('step-2')).toHaveAttribute(
      'data-consumes',
      `${channel.fundingTxHash}:0`
    );
    expect(screen.getByTestId('step-2')).toHaveAttribute('data-carries', '0');
    expect(screen.getByTestId('step-3')).toHaveTextContent(
      `3 · Settle ${channel.settlementTxHash} | Closed`
    );
    expect(screen.getByTestId('step-3')).toHaveAttribute(
      'data-consumes',
      `${channel.closeTxHash}:0`
    );
  });

  it('keeps the lock evidence in tier 2: 96 px boundary, quiet 13 px headings (FF-C5, FF-C8, R6)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2).toHaveClass('mt-24', 'border-t', 'border-base-border');
    expect(tier2.parentElement!.className).not.toMatch(/space-y-/);
    for (const name of ['The two locks', 'Witnesses and timing']) {
      const heading = screen.getByRole('heading', { name });
      expect(tier2).toContainElement(heading);
      expect(heading).toHaveClass('text-body', 'text-text');
    }
    expect(screen.getByText(fullText('Fiber Funding Lock · args, 20 bytes'))).toBeInTheDocument();
    expect(
      screen.getByText('blake160 of the two parties’ aggregated public key')
    ).toBeInTheDocument();
    // final outputs name the party by address, not a lock hash (FF-C6)
    const outputs = screen.getByRole('heading', { name: 'Final transaction outputs' })
      .parentElement!.parentElement!;
    expect(within(outputs).getAllByRole('link', { name: 'ckb1…7sppedrr' })).toHaveLength(2);
    // every block height is written with separators (FF-C6)
    expect(container.textContent).not.toMatch(/#1563/);
  });

  it('reads the commitment delay as its bytes plus the decoded meaning, no decimal u64 (FF-C1)', () => {
    render(
      <FiberChannelBoard channel={forceClosed as FiberChannelDetail} evidence={waitingEvidence} />
    );
    expect(screen.getByText(fullText('Delay · 8 bytes, LE')).nextElementSibling).toHaveTextContent(
      // polish lane L's fix round (READ-L L10): a delay is a length of time, written as it was;
      // the header's position form ("770 / 1,313") is for a position in an epoch
      '0x01000000000100a0 = 0xa000010000000001 · relative · 1 + 0/1 epoch'
    );
    expect(screen.queryByText('11529216145580097537')).toBeNull();
    // Re-sync round B, rule 5 (H3, re-pinned: an absolute epoch was "absolute · 180 + 3/10
    // epochs"): a decoded epoch delay is relative by its shape (an absolute epoch is a
    // `delaySince`, worded by `sinceDelayWords`); the same assertion of the fraction stands.
    expect(formatEpochDelay({ epochs: 180, index: 3, length: 10 }, 'x')).toBe(
      'relative · 180 + 3/10 epochs'
    );
    expect(() =>
      formatEpochDelay({ epochs: 1, index: 2, length: 2 }, '11529216145580097537')
    ).toThrow('Fiber delay 11529216145580097537: invalid decoded epoch');
  });

  it('keeps a later commitment distinct from the force close while the settlement waits', () => {
    render(
      <FiberChannelBoard channel={forceClosed as FiberChannelDetail} evidence={waitingEvidence} />
    );
    expect(screen.getByTestId('step-2')).toHaveTextContent('2 · Force close');
    expect(screen.getByTestId('step-3')).toHaveTextContent(
      `3 · Updated commitment ${waitingEvidence.currentCommitment!.txHash}`
    );
    expect(screen.getByTestId('step-3')).toHaveAttribute('data-carries', '1');
    // Phase 5 (D14): a force-closed channel can take another step, so its steps are so far.
    expectPrompt(
      screen.getByRole('heading', { name: 'On chain three steps so far' }),
      'On chain',
      'three steps so far'
    );
    expect(
      screen.getByText(/Subsequent settlement cell: original delay is not reapplied/)
    ).toBeInTheDocument();
    expect(screen.getByText('9007199254740993')).toBeInTheDocument();
    expect(
      screen.getByRole('link', { name: `${waitingEvidence.currentCommitment!.txHash}:1` })
    ).toHaveAttribute('href', `/mainnet/cell/${waitingEvidence.currentCommitment!.txHash}-1`);
  });

  it('shows the settlement hash and flag of the 58-byte 0.7.0 layout as of the 57-byte one', () => {
    const v1: FiberChannelEvidence = {
      ...waitingEvidence,
      currentCommitment: {
        ...waitingEvidence.currentCommitment!,
        lockArgs: `0x${'44'.repeat(57)}01`,
        lockFormat: 'full58',
      },
    };
    render(<FiberChannelBoard channel={forceClosed as FiberChannelDetail} evidence={v1} />);
    expect(screen.getByText(fullText(/Fiber Commitment Lock · args, 58 bytes/))).toHaveTextContent(
      'full58'
    );
    expect(
      screen.getByText(fullText('Settlement hash / flag')).nextElementSibling
    ).toHaveTextContent(`0x${'66'.repeat(20)} · 1`);
  });

  it('names a legacy layout by its own length (56-byte daric args)', () => {
    const daric: FiberChannelEvidence = {
      ...waitingEvidence,
      currentCommitment: {
        ...waitingEvidence.currentCommitment!,
        lockArgs: `0x${'44'.repeat(56)}`,
        settlementHash: null,
        settlementFlag: null,
        lockFormat: 'legacy56',
        epochLock: 'legacyFormatRuleUnverified',
      },
    };
    render(<FiberChannelBoard channel={forceClosed as FiberChannelDetail} evidence={daric} />);
    expect(screen.queryByText(fullText('Settlement hash / flag'))).toBeNull();
    expect(
      screen.getByText('Legacy 56-byte form: the deployed delay rule is not asserted here.')
    ).toBeInTheDocument();
  });

  // Re-pinned on purpose (lane P4, the plan's P4 sentence: per-party in, back and net in tier 1;
  // renamed, it said "opening flows in tier 2"): the opening transaction's flows stand in tier 1, in
  // the exact form of the page of the thing itself (they were the column form, "1,000.00000000")
  it('renders the producer’s open channel: one step, still open, opening flows in tier 1', () => {
    expect(producerDetail.channelId).toBe(producerEvidence.channelId);
    const { container } = render(
      <FiberChannelBoard
        channel={producerDetail as FiberChannelDetail}
        evidence={producerEvidence as FiberChannelEvidence}
      />
    );
    // Phase 5 (D14): an open channel's one step, singular, so far.
    expectPrompt(
      screen.getByRole('heading', { name: 'On chain one step so far' }),
      'On chain',
      'one step so far'
    );
    expect(screen.getByTestId('step-1')).toHaveTextContent(/Still open after/);
    const amounts = Array.from(document.querySelectorAll('[data-ckb-amount]')).map((el) =>
      withoutClosingMark(el)
    );
    expect(amounts).toEqual(expect.arrayContaining(['1,000 CKB', '699 CKB', '+301 CKB']));
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(
      within(tier1).getByRole('heading', { name: 'Opening transaction, per party' })
    ).toBeInTheDocument();
    expect(screen.getByText(/output-only lock did not necessarily sign/)).toBeInTheDocument();
    expect(screen.getByText(/not a proven channel balance or payment/)).toBeInTheDocument();
    // Responsive fix plan 2026-11-01 (A3, report C#20): "net" never breaks from its value.
    const flow = screen.getByText((_, el) => el?.getAttribute('data-flow') === 'net');
    expect(tier1).toContainElement(flow);
    expect(flow).toHaveTextContent(/^net \+301 CKB$/);
    expect(flow).toHaveClass('whitespace-nowrap');
    for (const kind of ['in', 'back'])
      expect(screen.getByText((_, el) => el?.getAttribute('data-flow') === kind)).toHaveClass(
        'whitespace-nowrap'
      );
  });

  // The readability plan's P4 sentence: "the Fiber channel page states what moved in a sentence
  // and shows per-party in, back and net in tier 1" (review fiber-channel: two near-identical bars
  // of eight-decimal figures left the reader to work out what changed sides). The sentence is the
  // stages' own party flows (the API's figures: what each put in at the open and got back at the
  // close), in the summary form with the exact value in each figure's title; nothing is added or
  // subtracted in the page.
  it('states what moved in one sentence over the two splits, from the stages’ party flows (P4)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const moved = within(tier1).getByTestId('what-moved');
    expect(moved).toHaveTextContent(
      'ckb1…7sppedrr put in 1,000 CKB and got back 899.99 CKB; ckb1…rc5eyy6y put in 62 CKB and got back 161.99 CKB.'
    );
    expect(
      Array.from(moved.querySelectorAll('[data-ckb-amount]')).map((el) => el.getAttribute('title'))
    ).toEqual(['1,000.00000569 CKB', '899.99998733 CKB', '62.00000351 CKB', '161.99999545 CKB']);
    // a sentence that explains, in the reading ink, before the figure it reads
    expect(moved).toHaveClass('text-text', 'text-body', 'max-w-measure');
    const bar = container.querySelector('[data-split-bar]')!;
    expect(moved.compareDocumentPosition(bar) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // not a prose block of tier 1 (under 140 characters)
    expect(moved.textContent!.length).toBeLessThan(140);
  });

  // lane exactness, part A2 (the pages review's NOTE 4): each party's figures as the chain shows them, a zero said in
  // words, not only where both parties have one (a single-funded channel stated nothing, and a
  // close that paid one side read as if nothing were known of it)
  const withFlows = (stage: string, amounts: readonly [string, string]) => ({
    ...evidence,
    stages: evidence.stages.map((s) =>
      s.stage === stage
        ? {
            ...s,
            partyFlows: s.partyFlows.map((flow, i) => ({ ...flow, netReceived: amounts[i] })),
          }
        : s
    ),
  });
  it('says what a single-funded channel’s parties put in, a party with nothing in words', () => {
    render(
      <FiberChannelBoard
        channel={{
          ...channel,
          state: 'forceClosed',
          settlementTxHash: null,
          settlementBlock: null,
          settlementTimestamp: null,
        }}
        evidence={{
          ...withFlows('opening', ['-100000000569', '0']),
          stages: withFlows('opening', ['-100000000569', '0']).stages.filter(
            (s) => s.stage !== 'settlement'
          ),
        }}
      />
    );
    expect(screen.getByTestId('what-moved')).toHaveTextContent(
      'ckb1…7sppedrr put in 1,000 CKB and ckb1…rc5eyy6y nothing; nothing has been paid out yet.'
    );
    // a split of one side is no split: no bar is drawn
    expect(document.querySelector('[data-split-bar]')).toBeNull();
  });
  it('says a close that paid everything to one side, the other side’s nothing in words', () => {
    render(
      <FiberChannelBoard
        channel={channel}
        evidence={withFlows('settlement', ['106199998278', '0'])}
      />
    );
    expect(screen.getByTestId('what-moved')).toHaveTextContent(
      'ckb1…7sppedrr put in 1,000 CKB and got back 1,061 CKB; ckb1…rc5eyy6y put in 62 CKB and got back nothing.'
    );
  });
  // Re-pinned on purpose (lane Y, Y2; B7: "the 250 / 500 split four times"): where the split at
  // the open is drawn, its figures are the bar's labels (a chart that shows amounts carries
  // values, the readability plan's P4) and the opening transaction's net; the sentence says what
  // the bar cannot, that nothing has been paid out (it read "ckb1…7sppedrr put in 1,000 CKB and
  // ckb1…rc5eyy6y 62 CKB; nothing has been paid out yet.", the bar's two labels again).
  it('says what a waiting channel’s parties put in, and that nothing is paid out yet (P4, Y2)', () => {
    render(
      <FiberChannelBoard
        channel={{
          ...channel,
          state: 'forceClosed',
          settlementTxHash: null,
          settlementBlock: null,
          settlementTimestamp: null,
        }}
        evidence={{ ...evidence, stages: evidence.stages.filter((s) => s.stage !== 'settlement') }}
      />
    );
    const moved = screen.getByTestId('what-moved');
    expect(moved).toHaveTextContent(/^Both put CKB in; nothing has been paid out yet\.$/);
    expect(moved.querySelector('[data-ckb-amount]')).toBeNull();
    const bar = document.querySelector('[data-split-bar]') as HTMLElement;
    expect(
      Array.from(bar.querySelectorAll('[data-ckb-amount]')).map((el) => el.textContent)
    ).toEqual(['1,000 CKB', '62 CKB']);
  });

  it('shows each party’s in, back and net of the opening transaction in tier 1 (P4)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const section = within(tier1).getByRole('heading', { name: 'Opening transaction, per party' })
      .parentElement!.parentElement!;
    const flows = (kind: string) =>
      Array.from(section.querySelectorAll(`[data-flow="${kind}"]`)).map((el) =>
        withoutClosingMark(el)
      );
    // the API's openingPartyFlows; re-pinned on purpose (polish lane L, 6.1; ruling 4: at most one
    // exact amount in a page's tier 1): the summary form, each exact in its title (it was exact)
    expect(flows('in')).toEqual(['in 1,500 CKB', 'in 1,500 CKB']);
    expect(flows('back')).toEqual(['back 499.99 CKB', 'back 1,437 CKB']);
    expect(flows('net')).toEqual(['net +1,000 CKB', 'net +62 CKB']);
    expect(
      Array.from(section.querySelectorAll('[data-flow="net"] [data-ckb-amount]')).map((el) =>
        el.getAttribute('title')
      )
    ).toEqual(['+1,000.00000569 CKB', '+62.00000351 CKB']);
    // each party is the row's key, out of the quiet ink
    const parties = within(section).getAllByRole('link', { name: /^ckb1…/ });
    expect(parties).toHaveLength(2);
    for (const link of parties) expect(link.closest('.text-text-dim')).toBeNull();
    // its caveat in one line under it; the whole caveat is tier 2's
    const caption = section.querySelector('p[data-role="caption"]')!;
    expect(caption).toHaveTextContent(
      'Net input includes the fee and any unrelated outputs: not a proven balance.'
    );
    expect(caption.textContent!.length).toBeLessThanOrEqual(MEASURE_CHARS);
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(tier2).toHaveTextContent(/An output-only lock did not necessarily sign it/);
  });

  it('keeps the timeline in tier 1 and steps the transaction cards back to tier 2 (P4)', () => {
    const { container } = render(<FiberChannelBoard channel={channel} evidence={evidence} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(
      within(tier1).getByRole('img', { name: /^Opened, force-closed 8d 3h later/ })
    ).toBeInTheDocument();
    for (const n of [1, 2, 3]) expect(tier2).toContainElement(screen.getByTestId(`step-${n}`));
    expect(
      within(tier2).getByRole('heading', { name: 'Each step, as a transaction' })
    ).toBeInTheDocument();
  });

  it('states a waiting channel’s live commitment in tier 1: the cell, what it holds, the wait (P4)', () => {
    const { container } = render(
      <FiberChannelBoard channel={forceClosed as FiberChannelDetail} evidence={waitingEvidence} />
    );
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const live = within(tier1).getByTestId('live-commitment');
    // re-pinned for lane exactness, part A (A5 iv): how the CKB divides between the two is not on chain while the
    // commitment is live (its lock holds only the settlement's 20-byte hash; the settlement's
    // witness and outputs show the amounts when it spends the cell), so the page says what the
    // chain holds (it said the cell holds "the last split both signed").
    // RE-PINNED (re-sync round E, round 2, G5): the fixture's channel has no observed party, so the
    // page claims no signed split for it; with the two parties observed it says the two's split.
    expect(live).toHaveTextContent(
      'The live commitment 0x55555555…555555:1 holds 1,000 CKB. How it divides is not on chain: the lock holds only a 20-byte hash of a settlement, and the settlement that spends this cell shows the amounts. The payout waits 1 epoch after the commitment.'
    );
    expect(within(live).getByRole('link', { name: /^0x55555555…555555:1$/ })).toHaveAttribute(
      'href',
      `/mainnet/cell/${waitingEvidence.currentCommitment!.txHash}-1`
    );
    const { container: two } = render(
      <FiberChannelBoard
        channel={{
          ...(forceClosed as FiberChannelDetail),
          observedParties: (twoParties as FiberChannelDetail).observedParties,
        }}
        evidence={waitingEvidence}
      />
    );
    expect(within(two).getByTestId('live-commitment')).toHaveTextContent(
      'How it divides between the two is not on chain: the lock holds only a 20-byte hash of the split both last signed, and the settlement that spends this cell shows the amounts.'
    );
  });

  it('claims no payments and no signed split for a channel with no observed party (re-sync round E, round 2, G5)', () => {
    // R6 conditioned the lede, the summary, the step captions and the timeline label on
    // `saysWhoActed`; the open step's box and the live commitment's split were left: they claimed
    // payments and a signed split for a cell anyone made or a miner's cellbase.
    const channel = { ...(forceClosed as FiberChannelDetail), observedParties: [] };
    render(<FiberChannelBoard channel={channel} evidence={waitingEvidence} />);
    expect(document.body.textContent).not.toMatch(
      /pay each other|paid each other|both last signed/
    );
    expect(screen.getByTestId('step-1')).toHaveTextContent('the funding cell held the channel');
    expect(screen.getByTestId('live-commitment')).toHaveTextContent(
      'How it divides is not on chain: the lock holds only a 20-byte hash of a settlement, and the settlement that spends this cell shows the amounts.'
    );
  });

  it('shows a token-funded channel’s token amount beside its CKB capacity (FF-C7)', () => {
    render(
      <FiberChannelBoard
        channel={{
          ...channel,
          udtTypeHash: `0x${'7f'.repeat(32)}`,
          udtAmount: '123450000',
        }}
        evidence={evidence}
        token={{ symbol: 'USDI', decimals: 6 }}
      />
    );
    // the token beside the figure in its summary form (readability R5, re-pinned on purpose: was
    // "123.450000")
    expect(screen.getByTestId('channel-pair')).toHaveTextContent('holds 123.45 USDI');
  });
});

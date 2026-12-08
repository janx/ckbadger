/**
 * A run's member (the owner's ruling of 2026-12-08, on the home feed's runs, "成员行不重复标题"): the
 * run's head says what its rows share (the title, the script code they called); a member draws
 * everything its ordinary row draws but its title's words, so it says what differs: who, how
 * much, where, when, and what the head says of its own transaction alone. One drawing path: the
 * member is `ActivityRow` with `member`, its head `ActivityRowHead`, its parties `Participants`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, within } from '@/__tests__/utils/test-utils';
import { atViewportWidth } from '@/__tests__/utils/viewport';
import { ActivityRow } from '@/components/activity/activity-row';
import { feedSamples, latestActivities } from '@/__tests__/msw/fixtures/home';
import { liveDotbitRegistrations } from '@/__tests__/msw/fixtures/live-feed-rows';
import { kindsRead } from '@/__tests__/utils/alternating-kinds';
import { activityRead } from '@/__tests__/utils/activity-read';
import { seededAddress } from '@/__tests__/utils/ckb-address';
import { formatTimeAgo } from '@/lib/utils';
import type { ParticipantInfo } from '@/lib/api';

const NOW = Date.parse('2026-12-08T08:00:00Z');

/** A .bit time oracle's call: one party, which sent and paid the fee. */
const oracle = () => kindsRead(NOW, 'O')[0];
/** The home fixture's DAO deposit: 102 CKB deposited, two parties. */
const deposit = latestActivities[1];

/**
 * A plain transfer of two parties whose lines are wide (an amount of seven digits and its occupied
 * bytes each): on the page, at 1440 px, the first party's line could not hold the evidence beside it
 * (fix round 1, FAULT 1).
 */
const wideTransfer = () => {
  const party = (
    seed: string,
    ckbDelta: string,
    usedDelta: string,
    sent: boolean
  ): ParticipantInfo => ({
    address: seededAddress(seed),
    lockHash: `0x${seed.padStart(64, '0')}`,
    lockHashPrefix: null,
    lockKind: 'Default Lock',
    roles: [],
    tags: 0,
    sent,
    ckbDelta,
    usedDelta,
    itemDeltas: [],
  });
  return activityRead({
    txHash: `0x54ae44ea${'ab'.repeat(25)}8e67ea`,
    blockNumber: 21_206_237,
    txIndex: 2,
    timestamp: String(NOW - 480_000),
    isCellbase: false,
    protocolActions: [],
    typeCalls: [],
    lockCalls: [],
    recognizedTypes: [],
    participants: [
      party('fqtzgrtw', '-608104100000000', '-6100000000', true),
      party('mcyy9v3v', '608104099990000', '6100000000', false),
    ],
  });
};

/** The member, drawn as the home feed draws it: a live feed's age. */
const member = (activity: Parameters<typeof ActivityRow>[0]['activity']) =>
  render(<ActivityRow activity={activity} age member />).container.querySelector(
    'article'
  ) as HTMLElement;

describe('a run’s member draws its row but the title’s words (ruling of 2026-12-08)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it('draws no title: no headline, no class mark, no script code; its line what its head says of it alone', () => {
    const article = member(deposit);
    expect(article.querySelector('[data-role="headline"]')).toBeNull();
    expect(article.querySelector('svg[data-class]')).toBeNull();
    expect(article).not.toHaveTextContent('DAO Deposit');
    // the code its rows share is its run's head's: no script's name
    expect(within(article).queryByRole('link', { name: 'Nervos DAO' })).toBeNull();
    // the deposit's own fact, at the left of its first line
    const head = article.querySelector('[data-role="row-head"]') as HTMLElement;
    expect(head.querySelector('[data-role="head-main"]')).toHaveTextContent(/^102 CKB locked$/);
    // the ordinary row says the same of the transaction after its title
    const row = render(<ActivityRow activity={deposit} age />).container.querySelector('article')!;
    expect(row.querySelector('[data-role="head-main"]')).toHaveTextContent(
      /^DAO Deposit · 102 CKB locked · Nervos DAO$/
    );
  });

  // Re-pinned on purpose and renamed (fix round 1, FAULT 1: the evidence is the member's first line,
  // first in the document, beside what the line says only where both fit; it was "says #block ·
  // hash · age at the right of its first line, …", an item after the line's words with ml-auto,
  // which wrapped under them)
  it('says #block · hash · age first on its first line, the hash its link to the transaction', () => {
    const article = member(deposit);
    const head = article.querySelector('[data-role="row-head"]') as HTMLElement;
    const evidence = head.querySelector('[data-role="evidence"]') as HTMLElement;
    // the line's first part: the evidence, then what the line says
    expect(head.firstElementChild).toBe(evidence);
    expect(
      evidence.compareDocumentPosition(head.querySelector('[data-role="head-main"]')!) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
    expect(evidence).toHaveClass('text-small');
    expect(evidence).toHaveTextContent(
      new RegExp(
        `^#20,819,141 · 0x02ababab…abab01 · ${formatTimeAgo(deposit.timestamp!, Date.now())}$`
      )
    );
    expect(within(evidence).getByRole('link', { name: '#20,819,141' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/20819141'
    );
    expect(within(evidence).getByRole('link', { name: '0x02ababab…abab01' })).toHaveAttribute(
      'href',
      `/mainnet/tx/${deposit.txHash}`
    );
    // its one link to the transaction: no headline links it
    expect(
      [...article.querySelectorAll('a')].filter(
        (a) => a.getAttribute('href') === `/mainnet/tx/${deposit.txHash}`
      )
    ).toHaveLength(1);
  });

  it('is one line where its head says nothing of it alone: who, how much, where, when', () => {
    vi.useFakeTimers({ toFake: ['Date'], now: NOW + 30_000 });
    const call = oracle();
    const article = member(call);
    // no head line: the oracle's script code is its run's
    expect(article.querySelector('[data-role="row-head"]')).toBeNull();
    const lines = article.querySelectorAll('[data-role="participant"]');
    expect(lines).toHaveLength(1);
    const line = lines[0] as HTMLElement;
    // who, how much (the fee it paid), and where and when: the evidence first on the member's
    // first line, beside the party's line (re-pinned on purpose, fix round 1, FAULT 1: it was an
    // item at the end of the party's own line, `ml-auto`, which wrapped under the line)
    expect(line.querySelector('[data-party]')).not.toBeNull();
    expect(line.querySelector('[data-role="ckb"]')).toHaveAttribute('data-fee', 'true');
    const first = article.querySelector('[data-role="first-line"]') as HTMLElement;
    expect(first).toContainElement(line);
    const evidence = first.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(line).not.toContainElement(evidence);
    expect(first.firstElementChild).toBe(evidence);
    expect(evidence).toHaveClass('text-small', 'leading-row');
    expect(evidence).toHaveTextContent(/^#21,000,000 · 0x00000000…0a1700 · 38s ago$/);
    expect(within(evidence).getByRole('link', { name: '0x00000000…0a1700' })).toHaveAttribute(
      'href',
      `/mainnet/tx/${call.txHash}`
    );
    // its parties stand at the member's left edge: no head line to stand 18 px in under
    expect(article.querySelector('[data-role="participants"]')).toHaveClass('-ml-[18px]');
  });

  it('keeps its parties’ lines as its ordinary row draws them: the parties, the amounts, the folds', () => {
    const sample = feedSamples.eightParties;
    const words = (article: Element) =>
      [...article.querySelectorAll('[data-role="participant"]')].map((line) => [
        line.querySelector('[data-party]')!.textContent,
        line.querySelector('[data-role="ckb"]')!.textContent,
      ]);
    const folds = (article: Element) =>
      within(article as HTMLElement)
        .getAllByRole('button')
        .map((b) => b.textContent!.replace(/\s+/g, ' '));
    const row = render(<ActivityRow activity={sample} age />).container.querySelector('article')!;
    const article = member(sample);
    expect(words(article)).toEqual(words(row));
    expect(words(article)).toHaveLength(5);
    expect(folds(article)).toEqual(folds(row));
    expect(folds(article)).toEqual(['+1 participant with no change', 'all 8 participants ↓']);
  });

  it('carries the count of actions alike its title says, where its title is not drawn', () => {
    const row = render(<ActivityRow activity={liveDotbitRegistrations} age />).container;
    const said = row.querySelector('[data-role="headline-count"]')!.textContent;
    expect(said).toMatch(/×3$/);
    const article = member(liveDotbitRegistrations);
    const count = article.querySelector('[data-role="headline-count"]') as HTMLElement;
    expect(count).toHaveTextContent(/^×3$/);
    expect(count.closest('[data-role="head-main"]')).not.toBeNull();
    expect(article.querySelector('[data-role="headline"]')).toBeNull();
  });

  it('is a child of its run, not a row: no rule of its own, a row’s hover and fresh highlight', () => {
    vi.useFakeTimers({ toFake: ['Date'], now: NOW + 30_000 });
    const call = oracle();
    const { container } = render(<ActivityRow activity={call} age member fresh />);
    const article = container.querySelector('article') as HTMLElement;
    expect(article).toHaveAttribute('data-run-member', call.txHash);
    expect(article).not.toHaveAttribute('data-feed-row');
    expect(article).not.toHaveClass('border-b');
    expect(article).toHaveClass('bg-jade/5');
    expect(article).toHaveAttribute('title', `${call.txHash} · 38s ago`);
  });

  // Re-pinned on purpose and renamed (fix round 1, FAULTS 1 and 2: below sm the evidence is the
  // member's first line, what it says under it, a phone row's order less the head; and its hash the
  // tight form a phone row writes, so the evidence is one line at 360 and 390 px. It was "below sm,
  // stands its evidence on the line under its first line, as a row’s", the hash at the row size,
  // which broke the age onto a line of its own)
  it('below sm, makes its evidence its first line, the hash tight, what it says under it', () => {
    atViewportWidth(390);
    const withHead = member(deposit);
    const head = withHead.querySelector('[data-role="row-head"]') as HTMLElement;
    const evidence = head.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(head.firstElementChild).toBe(evidence);
    // a line of its own: the whole of its row below sm, its natural width from sm
    expect(evidence).toHaveClass('basis-full', 'sm:basis-auto');
    expect(evidence).toHaveTextContent(/^#20,819,141 · 0x02ab…ab01 · /);
    expect(head.querySelector('[data-role="head-main"]')).toHaveTextContent(/^102 CKB locked$/);
    const oneLine = member(oracle());
    const first = oneLine.querySelector('[data-role="first-line"]') as HTMLElement;
    const own = first.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(first.firstElementChild).toBe(own);
    expect(own).toHaveClass('basis-full', 'sm:basis-auto');
    expect(own).toHaveTextContent(/^#21,000,000 · 0x0000…1700 · /);
    expect(
      own.compareDocumentPosition(first.querySelector('[data-role="party-line"]')!) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).toBeTruthy();
  });

  // Fix round 1, FAULT 1 (the lead's look at 1440, 640 and 390 px): a transfer member's first party
  // line could not hold the evidence beside it, so the evidence wrapped under it and stood between
  // the transfer's two parties. The evidence is never between a member's lines: it is the member's
  // first line. jsdom lays nothing out, so this pins the structure and the wrapping rule: the
  // evidence first in the document, sharing a wrapping row with the first party's line alone, the
  // row laid from its right (`flex-row-reverse flex-wrap`): beside the line where both fit, on a
  // line of its own above it, at the right edge, where they do not. The page shows the rest.
  it('draws a member of two parties with its evidence first, never between its parties', () => {
    vi.useFakeTimers({ toFake: ['Date'], now: NOW });
    const article = member(wideTransfer());
    const lines = [...article.querySelectorAll('[data-role="participant"]')];
    expect(lines).toHaveLength(2);
    const evidences = article.querySelectorAll('[data-role="evidence"]');
    expect(evidences).toHaveLength(1);
    const [evidence] = evidences;
    // before both parties in the document
    for (const line of lines)
      expect(
        evidence.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING
      ).toBeTruthy();
    // its row holds the first party's line and nothing more: the second follows the row
    const first = article.querySelector('[data-role="first-line"]') as HTMLElement;
    expect(first).toContainElement(lines[0] as HTMLElement);
    expect(first).not.toContainElement(lines[1] as HTMLElement);
    expect(first.firstElementChild).toBe(evidence);
    // the wrapping rule: a row laid from the right, wrapping, the evidence at its natural width from
    // sm, the line growing into the room it leaves
    expect(first).toHaveClass('flex', 'flex-row-reverse', 'flex-wrap');
    expect(evidence).toHaveClass('sm:basis-auto');
    expect(lines[0].closest('[data-role="first-content"]')).toHaveClass('grow', 'min-w-0');
    // from sm the hash is the row form
    expect(evidence).toHaveTextContent(/^#21,206,237 · 0x54ae44ea…8e67ea · 8m ago$/);
  });

  // Fix round 1, FAULT 1, the same rule for a member whose line says something of it (its actions'
  // facts, its ×k): its evidence was an item after them, `ml-auto`, and where they were long it
  // wrapped under them, between that line and the party lines. It is first on that line now.
  it('keeps its evidence first where its line says much: never between that line and its parties', () => {
    const article = member(liveDotbitRegistrations);
    const head = article.querySelector('[data-role="row-head"]') as HTMLElement;
    const evidence = head.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(head.firstElementChild).toBe(evidence);
    expect(head).toHaveClass('flex', 'flex-row-reverse', 'flex-wrap');
    expect(article.querySelectorAll('[data-role="evidence"]')).toHaveLength(1);
    for (const line of article.querySelectorAll('[data-role="participant"]'))
      expect(
        evidence.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING
      ).toBeTruthy();
  });

  it('refuses another evidence or a figure: its first line carries its own', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() =>
      render(<ActivityRow activity={deposit} member evidence={<span>#1</span>} />)
    ).toThrow(/a run's member draws the row's own evidence/);
    expect(() =>
      render(
        <ActivityRow
          activity={deposit}
          member
          figure={{ label: 'received', unit: 'CKB', value: <span>1</span> }}
        />
      )
    ).toThrow(/a run's member draws the row's own evidence/);
  });
});

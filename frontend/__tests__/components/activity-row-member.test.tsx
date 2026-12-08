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
import { formatTimeAgo } from '@/lib/utils';

const NOW = Date.parse('2026-12-08T08:00:00Z');

/** A .bit time oracle's call: one party, which sent and paid the fee. */
const oracle = () => kindsRead(NOW, 'O')[0];
/** The home fixture's DAO deposit: 102 CKB deposited, two parties. */
const deposit = latestActivities[1];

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

  it('says #block · hash · age at the right of its first line, the hash its link to the transaction', () => {
    const article = member(deposit);
    const head = article.querySelector('[data-role="row-head"]') as HTMLElement;
    const evidence = head.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(evidence).toHaveClass('ml-auto', 'text-small');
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
    // who, how much (the fee it paid), and at its right where and when
    expect(line.querySelector('[data-party]')).not.toBeNull();
    expect(line.querySelector('[data-role="ckb"]')).toHaveAttribute('data-fee', 'true');
    const evidence = line.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(evidence).toHaveClass('ml-auto', 'text-small', 'leading-row');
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

  it('below sm, stands its evidence on the line under its first line, as a row’s', () => {
    atViewportWidth(390);
    const withHead = member(deposit);
    const head = withHead.querySelector('[data-role="row-head"]') as HTMLElement;
    expect(head).toHaveTextContent(/^102 CKB locked$/);
    const under = withHead.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(head.contains(under)).toBe(false);
    expect(head.compareDocumentPosition(under) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // the evidence's one drawing at every width (TxRow's, a row's): the hash at its row size
    expect(under).toHaveTextContent(/^#20,819,141 · 0x02ababab…abab01 · /);
    const oneLine = member(oracle());
    const line = oneLine.querySelector('[data-role="participant"]') as HTMLElement;
    const partyLine = line.querySelector('[data-role="party-line"]') as HTMLElement;
    const evidence = line.querySelector('[data-role="evidence"]') as HTMLElement;
    expect(partyLine.contains(evidence)).toBe(false);
    expect(
      partyLine.compareDocumentPosition(evidence) & Node.DOCUMENT_POSITION_FOLLOWING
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

import { beforeEach, describe, expect, it } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { FiberChannelBoard } from '@/components/fiber/fiber-channel-board';
import type { FiberChannel, FiberChannelDetail, FiberChannelEvidence } from '@/lib/api';
import { shortenHash } from '@/lib/shorten';
import cellbaseDetail from '@/__tests__/fixtures/fiber-cellbase-detail.json';
import spentIntoDetail from '@/__tests__/fixtures/fiber-spent-into-commitment-detail.json';
import oneForceClosed from '@/__tests__/fixtures/fiber-one-party-force-closed-detail.json';
import oneSettled from '@/__tests__/fixtures/fiber-one-party-settled-detail.json';
import twoParties from '@/__tests__/fixtures/fiber-open.json';
import openOne from '@/__tests__/fixtures/fiber-open-detail.json';
import cellbaseEvidence from '@/__tests__/fixtures/fiber-cellbase-evidence.json';
import spentIntoEvidence from '@/__tests__/fixtures/fiber-spent-into-commitment-evidence.json';
import oneForceClosedEvidence from '@/__tests__/fixtures/fiber-one-party-force-closed-evidence.json';
import oneSettledEvidence from '@/__tests__/fixtures/fiber-one-party-settled-evidence.json';
import openOneEvidence from '@/__tests__/fixtures/fiber-evidence-open.json';
import c07e from '@/__tests__/fixtures/fiber-channel-c07e.json';

/**
 * Re-sync round B, round 2 (R6): the channel page says who acted ("the two closed it together",
 * "one side closed it", "without a joint signature", "both signed", "the parties put") only for a
 * channel with two observed parties whose close made no other channel's commitment cell. For a
 * channel with none or one (a cellbase's, a splice's new channel, a channel opened beside one
 * owner's change) and for a funding cell spent inside another channel's force close, it states
 * what happened to the funding cell and no more. The channels are the API's own (exported by
 * `api_fiber::every_fiber_shape_reads_alike_over_a_live_and_a_bulk_store`).
 * Re-sync round E, round 2, G5: also the open step's box ("while the two pay each other off
 * chain") and the live commitment's "the split both last signed", which claim payments and a signed
 * split for a cell anyone made or a miner's cellbase. Round 4, J6: the open channel's lede and
 * summary ("its payments never touch the chain") and the Settle step's caption ("the last agreed
 * split paid out") too; a sentence about what the lock's mechanism allows ("so the other side can
 * answer with a newer state") stays.
 * Round 6, L6: a payment in the singular too, and "the amount that changed sides" (this channel's
 * two splits: said where the row shows the two).
 */
const WHO_ACTED =
  /together|one side|joint signature|Both signed|The parties put|both had signed|pay each other|paid each other|both last signed|payments?\b|agreed split|changed sides/;
/**
 * Round 6, L6: the sentences WHO_ACTED meets that are the mechanism's, by G5's rule, each by its
 * words: what the chain sees of any Fiber channel (the tier-2 words and the splits' caption), and
 * what the opening's net input is (a figure's definition, for every channel).
 */
const MECHANISM = [
  'The chain never sees a Fiber payment, only the split when the channel opens and the split when it closes.',
  'The chain sees no Fiber payment, only the split at the open and the close.',
  'it is not a proven channel balance or payment.',
];
/**
 * The page's sentences, without the state's name: "closed together" is the name of the
 * `cooperativelyClosed` state (the hero's state, the timeline's point, the list's filter), not a
 * sentence, and R6 leaves it; and "its two key holders together" is the funding lock's rule.
 */
const sentences = () =>
  MECHANISM.reduce(
    (text, words) => text.replaceAll(words, ''),
    document.body
      .textContent!.replaceAll('closed together', '')
      .replace('its two key holders together', '')
  );
const lede = (start: RegExp) =>
  within(screen.getByRole('region', { name: 'Fiber channel' })).getByText(start);
const summary = () => screen.getByTestId('channel-summary');
const timeline = (container: HTMLElement) =>
  container.querySelector('svg[aria-label^="Opened"]') as SVGElement;

describe('the channel page says who acted only where the row shows it (round 2, R6)', () => {
  beforeEach(() => {
    server.use(
      http.get('/api/:network/v1/transactions/:hash/detail', () =>
        HttpResponse.json({ error: 'not_found' }, { status: 404 })
      ),
      http.get('/api/:network/v1/fiber/channels/:id/evidence', () =>
        HttpResponse.json({ error: 'not_found' }, { status: 404 })
      )
    );
  });

  it('a cellbase’s channel, no party, closed with no commitment cell: the cell spent, no more', () => {
    const channel = cellbaseDetail as FiberChannelDetail;
    expect([channel.state, channel.observedParties, channel.closeCommitmentChannelId]).toEqual([
      'cooperativelyClosed',
      [],
      null,
    ]);
    const { container } = render(<FiberChannelBoard channel={channel} />);
    expect(lede(/^Spent /)).toHaveTextContent(
      /^Spent 10m after it opened, with no commitment cell\.$/
    );
    expect(summary()).toHaveTextContent(
      /^10m later its funding cell was spent with no commitment cell\.$/
    );
    expect(document.body).toHaveTextContent(
      'CKB went into one cell under Fiber Funding Lock, which only its two key holders together can unlock.'
    );
    expect(document.body).toHaveTextContent('The funding cell was spent with no commitment cell.');
    expect(timeline(container)).toHaveAttribute(
      'aria-label',
      'Opened, funding cell spent 10m later'
    );
    expect(sentences()).not.toMatch(WHO_ACTED);
  });

  it('a funding cell spent inside another channel’s force close: into that commitment cell', () => {
    const channel = spentIntoDetail as FiberChannelDetail;
    const other = channel.closeCommitmentChannelId!;
    expect(other).toMatch(/^0x[0-9a-f]{64}$/);
    render(<FiberChannelBoard channel={channel} />);
    expect(lede(/^Spent /)).toHaveTextContent(
      /^Spent 2h after it opened, into another channel’s commitment cell\.$/
    );
    expect(summary()).toHaveTextContent(
      `2h later its funding cell was spent into the commitment cell of channel ${shortenHash(other, 'row')}.`
    );
    expect(
      within(summary()).getByRole('link', { name: shortenHash(other, 'row') })
    ).toHaveAttribute('href', `/mainnet/fiber/channels/${other}`);
    expect(document.body).toHaveTextContent(
      'The funding cell was spent into another channel’s commitment cell.'
    );
  });

  it('two observed parties, spent inside another channel’s force close: still no "together"', () => {
    // Drawn (round 8, T5: the note this combination lacked): no exported channel has both, so two
    // answers are joined to reach the two-party branch of a funding cell spent into another
    // channel's commitment cell. The detail is the splice channel's `/fiber/channels/{S}`
    // (`fiber-spent-into-commitment-detail`, `api_fiber`'s
    // `every_fiber_shape_reads_alike_over_a_live_and_a_bulk_store`, no observed party), its parties
    // are `/fiber/channels/0x0101…01`'s (`fiber-open`, two).
    const channel: FiberChannelDetail = {
      ...(spentIntoDetail as FiberChannelDetail),
      observedParties: (twoParties as FiberChannel).observedParties,
    };
    expect(channel.observedParties).toHaveLength(2);
    render(<FiberChannelBoard channel={channel} />);
    expect(lede(/^Spent /)).toHaveTextContent('into another channel’s commitment cell.');
    expect(summary()).toHaveTextContent('later its funding cell was spent into the commitment');
    expect(summary().textContent).not.toMatch(WHO_ACTED);
  });

  it('one observed party, force closed: spent into a commitment cell, no "one side"', () => {
    const channel = oneForceClosed as FiberChannelDetail;
    expect([channel.state, channel.observedParties.length]).toEqual(['forceClosed', 1]);
    render(<FiberChannelBoard channel={channel} />);
    expect(summary()).toHaveTextContent(
      /2h 40m later its funding cell was spent into a commitment cell\.$/
    );
    expect(document.body).toHaveTextContent('The funding cell was spent into a commitment cell.');
    expect(sentences()).not.toMatch(WHO_ACTED);
  });

  it('one observed party, settled: the settlement spent that cell', () => {
    const channel = oneSettled as FiberChannelDetail;
    expect([channel.state, channel.observedParties.length]).toEqual(['settled', 1]);
    render(<FiberChannelBoard channel={channel} />);
    expect(summary()).toHaveTextContent(
      /10m later its funding cell was spent into a commitment cell, and the settlement spent that cell\.$/
    );
    expect(summary().textContent).not.toMatch(WHO_ACTED);
    // Re-sync round E, round 4, J6: the whole page, the Settle step's caption among it.
    expect(sentences()).not.toMatch(WHO_ACTED);
  });

  it('one observed party, open: its funding cell holds the channel, no payments claimed (round 4, J6)', () => {
    const channel = openOne as FiberChannelDetail;
    expect([channel.state, channel.observedParties.length]).toEqual(['open', 1]);
    render(<FiberChannelBoard channel={channel} />);
    expect(lede(/^Open for /)).toHaveTextContent(/; its funding cell holds the channel\.$/);
    expect(summary()).toHaveTextContent(/; its funding cell holds the channel\.$/);
    expect(sentences()).not.toMatch(WHO_ACTED);
  });
});

/**
 * Round 6, L6: the board WITH its evidence (the API's, exported beside each detail by
 * `api_fiber::every_fiber_shape_reads_alike_over_a_live_and_a_bulk_store`), so the sentences that
 * need it (the live commitment, what moved inside the channel, the two captions, the two locks)
 * are on the page the test reads; and the two-party side of each conditioned sentence, pinned.
 */
describe('the channel page with its evidence (round 6, L6)', () => {
  beforeEach(() => {
    server.use(
      http.get('/api/:network/v1/transactions/:hash/detail', () =>
        HttpResponse.json({ error: 'not_found' }, { status: 404 })
      )
    );
  });

  it.each([
    ['a cellbase’s channel', cellbaseDetail, cellbaseEvidence],
    ['a funding cell spent into another channel’s commitment', spentIntoDetail, spentIntoEvidence],
    ['one observed party, force closed', oneForceClosed, oneForceClosedEvidence],
    ['one observed party, settled', oneSettled, oneSettledEvidence],
    ['one observed party, open', openOne, openOneEvidence],
  ])('%s: no sentence says who acted', (_, detail, evidence) => {
    render(
      <FiberChannelBoard
        channel={detail as FiberChannelDetail}
        evidence={evidence as FiberChannelEvidence}
      />
    );
    expect(screen.getByRole('heading', { name: /The two locks/ })).toBeInTheDocument();
    expect(sentences()).not.toMatch(WHO_ACTED);
  });

  it('two observed parties, the funding cell spent into another channel’s commitment cell: no amount that changed sides', () => {
    // c07e's two parties and its evidence (both splits drawn), its close made into another
    // channel's commitment cell, as the reader's case: the row does not show who acted. Round 7,
    // P4: a combination NO route answers (a channel whose own force close made a commitment cell
    // has no `closeCommitmentChannelId`), drawn to reach the branch: `c07e.channel` and
    // `c07e.evidence` are `/fiber/channels/{c07e}` and its `/evidence` (mainnet), the id beside
    // them is `/fiber/channels/{S}`'s (`api_fiber`'s splice channel).
    const channel: FiberChannelDetail = {
      ...(c07e.channel as FiberChannelDetail),
      closeCommitmentChannelId: (spentIntoDetail as FiberChannelDetail).closeCommitmentChannelId,
    };
    render(
      <FiberChannelBoard channel={channel} evidence={c07e.evidence as FiberChannelEvidence} />
    );
    expect(document.body).toHaveTextContent(
      'Both splits include fees, and the chain does not say which side paid them.'
    );
    expect(sentences()).not.toMatch(WHO_ACTED);
  });

  it('two observed parties, settled, with its evidence: the amount that changed sides is not shown', () => {
    render(
      <FiberChannelBoard
        channel={c07e.channel as FiberChannelDetail}
        evidence={c07e.evidence as FiberChannelEvidence}
      />
    );
    expect(document.body).toHaveTextContent(
      'Both splits include fees, and the chain does not say which side paid them, so the amount that changed sides is not shown.'
    );
  });

  it('a cooperatively closed channel with no party: the timeline’s point says what its label says', () => {
    const { container } = render(
      <FiberChannelBoard
        channel={cellbaseDetail as FiberChannelDetail}
        evidence={cellbaseEvidence as FiberChannelEvidence}
      />
    );
    const svg = timeline(container);
    expect(svg).toHaveAttribute('aria-label', 'Opened, funding cell spent 10m later');
    expect(svg.textContent).toContain('funding cell spent');
    expect(svg.textContent).not.toContain('closed together');
  });

  it('two observed parties, open: its payments never touch the chain', () => {
    // Round 7, P4: a combination NO route answers, drawn to reach the two-party branch: the
    // detail is `/fiber/channels/0xf0f0…f0` (`api_fiber`'s
    // `fiber_open_evidence_uses_canonical_node_bytes_and_party_flows`, one observed party), its
    // parties are `/fiber/channels/0x0101…01`'s (`fiber-open`, two), the evidence is 0xf0f0…f0's
    // `/evidence` (`fiber-evidence-open`) (round 8, T5: the channel named).
    const channel: FiberChannelDetail = {
      ...(openOne as FiberChannelDetail),
      observedParties: (twoParties as FiberChannel).observedParties,
    };
    render(
      <FiberChannelBoard channel={channel} evidence={openOneEvidence as FiberChannelEvidence} />
    );
    expect(lede(/^Open for /)).toHaveTextContent(/; its payments never touch the chain\.$/);
    // re-pinned on purpose (polish lane H, 2.3): the tier-2 summary's next paragraph says what
    // the chain sees of a Fiber payment, so its story says what the funding cell does
    expect(summary()).toHaveTextContent(/; its funding cell holds the channel\.$/);
  });

  // Polish lane H (2.3): "payments never touch the chain" stood six times on the open channel's
  // page (the lede, the splits' caption, the timeline's segment; in tier 2 the open step's box and
  // the summary twice). Tier 1 says it once: in the lede where the lede says it, else as the
  // splits' caption; the timeline names its segment by its length alone.
  it('says the payments are off chain once in tier 1', () => {
    const channel: FiberChannelDetail = {
      ...(openOne as FiberChannelDetail),
      observedParties: (twoParties as FiberChannel).observedParties,
    };
    const { container } = render(
      <FiberChannelBoard channel={channel} evidence={openOneEvidence as FiberChannelEvidence} />
    );
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    const said = tier1.textContent!.match(/touch the chain|off chain|sees no Fiber payment/g) ?? [];
    expect(said).toHaveLength(1);
    expect(timeline(container).textContent).not.toMatch(/payments/);
  });

  // Polish lane H (2.4): the commitment's delay rule names the chain's tip, in the chain's words
  // (it said "indexed tip at 0+18/1800", the indexer's)
  // Fix round (READ-F F10): the sentence has one home in tier 1 that does not depend on a split
  // being drawable: the lede where the lede says it, else under the timeline, which every channel
  // draws. A closed channel with no split to draw (here read without its evidence) said it nowhere.
  it('says the chain sees no Fiber payment once in tier 1, with no split drawn', () => {
    const channel = c07e.channel as FiberChannelDetail;
    const { container } = render(<FiberChannelBoard channel={channel} />);
    const tier1 = container.querySelector('[data-tier="1"]') as HTMLElement;
    expect(tier1.querySelector('[data-split-bar]')).toBeNull();
    const said = tier1.textContent!.match(/touch the chain|off chain|sees no Fiber payment/g) ?? [];
    expect(said).toHaveLength(1);
  });

  it('says where the tip stands against the first settlement delay, in the chain’s words', () => {
    render(
      <FiberChannelBoard
        channel={oneForceClosed as FiberChannelDetail}
        evidence={oneForceClosedEvidence as FiberChannelEvidence}
      />
    );
    expect(screen.getByText('delay rule').nextElementSibling).toHaveTextContent(
      'first settlement delay waiting: ready at epoch 6+1/100; the tip is at epoch 0+18/1800'
    );
    expect(document.body).not.toHaveTextContent(/indexed tip/);
  });

  it('two observed parties, settled: the last agreed split paid out', () => {
    const channel = c07e.channel as FiberChannelDetail;
    expect([channel.state, channel.observedParties.length]).toEqual(['settled', 2]);
    render(
      <FiberChannelBoard channel={channel} evidence={c07e.evidence as FiberChannelEvidence} />
    );
    expect(document.body).toHaveTextContent(
      'After the wait, the commitment cell was spent and the last agreed split paid out.'
    );
  });
});

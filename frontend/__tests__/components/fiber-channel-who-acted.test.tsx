import { beforeEach, describe, expect, it } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { FiberChannelBoard } from '@/components/fiber/fiber-channel-board';
import type { FiberChannel, FiberChannelDetail } from '@/lib/api';
import { shortenHash } from '@/lib/shorten';
import cellbaseDetail from '@/__tests__/fixtures/fiber-cellbase-detail.json';
import spentIntoDetail from '@/__tests__/fixtures/fiber-spent-into-commitment-detail.json';
import oneForceClosed from '@/__tests__/fixtures/fiber-one-party-force-closed-detail.json';
import oneSettled from '@/__tests__/fixtures/fiber-one-party-settled-detail.json';
import twoParties from '@/__tests__/fixtures/fiber-open.json';
import openOne from '@/__tests__/fixtures/fiber-open-detail.json';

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
 */
const WHO_ACTED =
  /together|one side|joint signature|Both signed|The parties put|both had signed|pay each other|paid each other|both last signed|payments|agreed split/;
/**
 * The page's sentences, without the state's name: "closed together" is the name of the
 * `cooperativelyClosed` state (the hero's state, the timeline's point, the list's filter), not a
 * sentence, and R6 leaves it; and "its two key holders together" is the funding lock's rule.
 */
const sentences = () =>
  document.body
    .textContent!.replaceAll('closed together', '')
    .replace('its two key holders together', '');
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

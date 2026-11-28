import { describe, expect, it } from 'vitest';
import { http, HttpResponse } from 'msw';
import { render, screen, within } from '@/__tests__/utils/test-utils';
import { server } from '@/__tests__/msw/server';
import { textRunPx } from '@/__tests__/utils/tailwind-box';
import { pagedRead } from '@/__tests__/utils/paged-read';
import { MnftDetail } from '@/components/asset/mnft-detail';
import bothLive from '@/__tests__/fixtures/mnft-two-cells/both-live.json';
import oneSpentRowLive from '@/__tests__/fixtures/mnft-two-cells/one-spent-row-live.json';
import oneSpentRowNotLive from '@/__tests__/fixtures/mnft-two-cells/one-spent-row-not-live.json';
import bothSpent from '@/__tests__/fixtures/mnft-two-cells/both-spent.json';
import oneTransferredLast from '@/__tests__/fixtures/mnft-two-cells/one-transferred-last.json';
import heldAlone from '@/__tests__/fixtures/mnft-two-cells/held-alone.json';
import threeLive from '@/__tests__/fixtures/mnft-two-cells/three-live.json';
import threeOneSpent from '@/__tests__/fixtures/mnft-two-cells/three-one-spent.json';

/**
 * Re-sync round E, round 6, L3: the token's page names the cell the API names. The fixtures are
 * the API's answers on R1's chains (one m-NFT token id with two cells), written and held by
 * `api_mnft_one_id_two_cells::the_token_pages_fixtures_are_the_apis_answers`.
 */
interface Answers {
  detail: { nftId: string; txHash: string | null; outputIndex: number | null; isLive: boolean };
  protocol: {
    versions: {
      cell: { txHash: string; outputIndex: number; isLive: boolean; ownerAddress: string };
    }[];
  };
  /** The token's versions, each with what made it (fix round, READ-M M4). */
  versions: { data: { txHash: string; outputIndex: number }[]; total: number };
  collection: Record<string, unknown>;
}

const EMPTY_PAGE = pagedRead({ data: [], total: 0, limit: 20, nextCursor: null, hasMore: false });

function serve(answers: Answers) {
  server.use(
    http.get('/api/:network/v1/assets/objects/items/:id', () => HttpResponse.json(answers.detail)),
    http.get('/api/:network/v1/assets/objects/items/:id/protocol', () =>
      HttpResponse.json(answers.protocol)
    ),
    http.get('/api/:network/v1/assets/objects/items/:id/cell-versions', () =>
      HttpResponse.json(answers.versions)
    ),
    http.get('/api/:network/v1/assets/objects/items/:id/activity-feed', () =>
      HttpResponse.json(EMPTY_PAGE)
    ),
    http.get('/api/:network/v1/assets/objects/items/:id/transactions', () =>
      HttpResponse.json(EMPTY_PAGE)
    ),
    http.get('/api/:network/v1/assets/objects/:id', () => HttpResponse.json(answers.collection))
  );
}

const cells = (answers: Answers) => answers.protocol.versions.map((version) => version.cell);
// a link's path on the mainnet the test realm serves
const cellHref = (cell: { txHash: string; outputIndex: number }) =>
  `/mainnet/cell/${cell.txHash}-${cell.outputIndex}`;

/** The page, once its evidence is read: the metrics, the state sentence. */
async function renderPage(answers: Answers) {
  serve(answers);
  render(<MnftDetail objectId={answers.detail.nftId} />);
  await screen.findByRole('region', { name: 'History' });
  return screen.findByText(SENTENCE);
}

/** What the page says of one chain, which an id with two cells never is. */
function expectNoOneChainWords() {
  // the life sentence and the transfer count (L3), then round 7's P2: "Last moved" and its title,
  // the lock footnote ("Lock: … at issue → … since …" / "… throughout."), and the versions' life
  // labels "Now" / "Moved"
  expect(document.body.textContent).not.toMatch(
    /transfers? since issue|where it sits now|then moved|[Ll]ast moved|Lock: .*(at issue|throughout)/
  );
  expect(document.querySelector('[title^="last moved"]')).toBeNull();
  const labels = within(screen.getByRole('region', { name: 'History' }))
    .getAllByRole('link')
    .map((link) => link.textContent);
  expect(labels).not.toContain('Now');
  expect(labels).not.toContain('Moved');
}

/**
 * The page's sentence on a history that is not one chain (round 7, P3: true of a gap too; it was
 * "This token has had more than one cell at once.").
 */
const SENTENCE = /^This token was issued more than once: its cells are not one cell handed on\./;

/** The versions' labels, in the History region's order. */
function historyLabels(): (string | null)[] {
  return within(screen.getByRole('region', { name: 'History' }))
    .getAllByRole('link')
    .map((link) => link.textContent)
    .filter((text) => text !== null && /^(Issued|Transferred) · (live|spent)$/.test(text));
}

/** A metric's value, found by its label in the metrics row. */
function metric(label: string): HTMLElement {
  const row = screen.getByRole('region', { name: 'Metrics' });
  const term = within(row)
    .getAllByText(label)
    .find((el) => el.tagName === 'DT');
  if (!term?.nextElementSibling) throw new Error(`no ${label} metric`);
  return term.nextElementSibling as HTMLElement;
}

describe('the m-NFT token page of an id with two cells', () => {
  it('both live: the cell is the one the API states, and the other live cell is named', async () => {
    const answers = bothLive as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    const [first, last] = cells(answers);
    expect([answers.detail.txHash, answers.detail.outputIndex]).toEqual([
      last.txHash,
      last.outputIndex,
    ]);
    expect(within(metric('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${last.ownerAddress}`
    );
    const sentence = screen.getByText(SENTENCE);
    expect(sentence.textContent).toMatch(
      /^This token was issued more than once: its cells are not one cell handed on\. It is held in \S+:2; another cell of it is live too: \S+:1\.$/
    );
    const links = within(sentence)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(links).toEqual([cellHref(last), cellHref(first)]);
    expect(within(metric('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${last.ownerAddress}`
    );
    expectNoOneChainWords();
  });

  it('one spent, the row live: the owner is the new cell’s, the other live cell is named, no transfer counted', async () => {
    const answers = oneSpentRowLive as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    const [, other, now] = cells(answers);
    expect(now.isLive && other.isLive).toBe(true);
    expectNoOneChainWords();
    const sentence = screen.getByText(SENTENCE);
    const links = within(sentence)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(links).toEqual([cellHref(now), cellHref(other)]);
    expect(within(metric('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${now.ownerAddress}`
    );
    expectNoOneChainWords();
  });

  it('one spent, the row not live: no owner beside "Burned", and the cell that still lives is named', async () => {
    const answers = oneSpentRowNotLive as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    const live = cells(answers).filter((cell) => cell.isLive);
    expect(live).toHaveLength(1);
    expect(screen.getByText('Burned')).toBeInTheDocument();
    expect(within(metric('Owner')).queryByRole('link')).toBeNull();
    expectNoOneChainWords();
    const sentence = screen.getByText(SENTENCE);
    expect(sentence.textContent).toMatch(/reads as gone, though another cell of it is still live/);
    const links = within(sentence)
      .getAllByRole('link')
      .map((a) => a.getAttribute('href'));
    expect(links).toEqual([cellHref(live[0])]);
    expect(metric('Owner').textContent).toMatch(/No current owner/);
    expect(within(metric('Owner')).queryByRole('link')).toBeNull();
    expect(metric('CKB held in its cell').textContent).toMatch(/No current cell/);
    expectNoOneChainWords();
  });

  it('both spent: gone, no owner, no cell, no transfer counted', async () => {
    const answers = bothSpent as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    expect(screen.getByText('Burned')).toBeInTheDocument();
    expectNoOneChainWords();
    const sentence = screen.getByText(SENTENCE);
    expect(sentence.textContent).toMatch(/Its last event spent the last of them: it is gone\./);
    expect(within(sentence).queryAllByRole('link')).toHaveLength(0);
    expect(metric('Owner').textContent).toMatch(/No live owner/);
    expect(metric('CKB held in its cell').textContent).toMatch(/No live cell/);
    expectNoOneChainWords();
  });

  it('names an out point in a run that fits a 360 px page', async () => {
    const answers = bothLive as unknown as Answers;
    const sentence = await renderPage(answers);
    for (const link of within(sentence).getAllByRole('link'))
      expect(textRunPx(link.textContent!, sentence, 360)).toBeLessThanOrEqual(360 - 32);
  });

  /**
   * Re-sync round E, round 7, P1 (L3's lookup withdrawn): the page takes its cell from the
   * versions answer alone, the last live version; the detail and the versions are two reads of two
   * moments. A detail read after a transfer names a cell the versions do not hold yet: the page
   * renders, with the versions' last live cell.
   */
  it('a detail fresher than its versions: no throw, the versions’ last live cell', async () => {
    const answers = {
      ...(bothLive as unknown as Answers),
      detail: (oneSpentRowLive as unknown as Answers).detail,
    };
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    const lastLive = cells(answers)
      .filter((cell) => cell.isLive)
      .at(-1)!;
    expect(within(metric('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${lastLive.ownerAddress}`
    );
  });

  /**
   * P1, the first-load mix: the detail names a cell the versions, read a moment later, show spent
   * (the second cell transferred). Owner and CKB held are one cell's, the versions' last live one,
   * as the lede's.
   */
  it('a detail older than its versions: Owner and CKB held are the versions’ last live cell', async () => {
    const answers = {
      ...(oneTransferredLast as unknown as Answers),
      detail: (bothLive as unknown as Answers).detail,
    };
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    const lastLive = cells(answers)
      .filter((cell) => cell.isLive)
      .at(-1)! as unknown as { ownerAddress: string; capacity: string };
    expect(within(metric('Owner')).getByRole('link')).toHaveAttribute(
      'href',
      `/mainnet/address/${lastLive.ownerAddress}`
    );
    expect(metric('CKB held in its cell').textContent).toMatch(/499/);
    expect(lastLive.capacity).toBe('49900000000');
  });

  it('one cell transferred while the other lives: no one-chain statement (round 7, P2)', async () => {
    const answers = oneTransferredLast as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    expectNoOneChainWords();
    // each version by its own state: the first "Issued", any other "Created", live or spent
    // re-pinned on purpose (polish lane L's fix round, READ-L L2): each issue of the id is an issue,
    // in the m-NFT's own word (the others read "Created")
    // re-pinned on purpose (lane M's fix round, READ-M M4): each version by what made it, as the
    // indexer recorded it (the API's answer on this chain: two issues, then the spent one's cell
    // handed on), and its own state
    expect(historyLabels()).toEqual(['Issued · live', 'Issued · spent', 'Transferred · live']);
  });

  it('labels each version by its own state where the history is not one chain (P2)', async () => {
    for (const [fixture, labels] of [
      [bothLive, ['Issued · live', 'Issued · live']],
      [bothSpent, ['Issued · spent', 'Issued · spent']],
    ] as const) {
      const answers = fixture as unknown as Answers;
      serve(answers);
      const view = render(<MnftDetail objectId={answers.detail.nftId} />);
      await screen.findByRole('region', { name: 'History' });
      expect(historyLabels()).toEqual(labels);
      view.unmount();
    }
  });

  /** P3: each form of the sentence, asserted whole. */
  it.each([
    [
      'one cell left, live: "It is held in {out point}."',
      heldAlone,
      /^This token was issued more than once: its cells are not one cell handed on\. It is held in \S+:0\.$/,
    ],
    [
      'three live: the plural of the other live cells',
      threeLive,
      /^This token was issued more than once: its cells are not one cell handed on\. It is held in \S+:2; other cells of it are live too: \S+:1, \S+:1\.$/,
    ],
    [
      'the row not live beside two live cells: the plural',
      threeOneSpent,
      /^This token was issued more than once: its cells are not one cell handed on\. Its last event spent a cell of it, so it reads as gone, though other cells of it are still live: \S+:1, \S+:1\.$/,
    ],
  ])('%s', async (_, fixture, words) => {
    const answers = fixture as unknown as Answers;
    serve(answers);
    render(<MnftDetail objectId={answers.detail.nftId} />);
    await screen.findByRole('region', { name: 'History' });
    expect(screen.getByText(SENTENCE).textContent).toMatch(words);
  });
});

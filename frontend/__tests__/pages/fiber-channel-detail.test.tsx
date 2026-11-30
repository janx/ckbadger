import { describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@/__tests__/utils/test-utils';
import { http, HttpResponse } from 'msw';
import { server } from '@/__tests__/msw/server';
import FiberChannelDetailPage, { firstReads } from '@/app/fiber/channels/[id]/client-page';
import { askedRequests, askedTwice, renderWarmed } from '@/__tests__/utils/warmed';
import { expectTier1Budget } from '@/__tests__/utils/hierarchy';
import { scriptLookupKey } from '@/lib/script-pair';
import fixture from '@/__tests__/fixtures/fiber-channel-c07e.json';
import { fullText } from '@/__tests__/utils/full-text';

const id = fixture.channel.channelId;
vi.mock('@/src/navigation', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/src/navigation')>()),
  useParams: () => ({ id }),
  usePathname: () => `/fiber/channels/${id}`,
}));
vi.mock('@/components/layout/header', () => ({ Header: () => null }));

// The API's names, by pair (lane rd/api-lock-names, T N7): each of these locks by `type`; the
// same code hash by another hash type is another script, which the lookup does not name.
const NAMES: Record<string, string> = {
  [scriptLookupKey('0xe45b1f8f21bff23137035a3ab751d75b36a981deec3e7820194b9c042967f4f1', 'type')]:
    'Fiber Funding Lock',
  [scriptLookupKey('0x2d45c4d3ed3e942f1945386ee82a5d1b7e4bb16d7fe1ab015421174ab747406c', 'type')]:
    'Fiber Commitment Lock',
  [scriptLookupKey('0x9bd7e06f3ecf4be0f2fcd2188b23f1b9fcc88e5d4b65a8637b17723bbda3cce8', 'type')]:
    'Default Lock',
};

describe('Fiber channel page (FiberChannel board V66)', () => {
  it('heads the page like the board and tells the three on-chain steps with named locks', async () => {
    const txs = fixture.transactions as Record<string, Record<string, unknown>>;
    server.use(
      http.get('/api/:network/v1/fiber/channels/:id', () => HttpResponse.json(fixture.channel)),
      http.get('/api/:network/v1/fiber/channels/:id/evidence', () =>
        HttpResponse.json(fixture.evidence)
      ),
      http.get('/api/:network/v1/transactions/:hash/detail', ({ params }) =>
        HttpResponse.json(txs[String(params.hash)])
      ),
      http.post('/api/:network/v1/scripts/lookup', async ({ request }) => {
        // asked by pairs (lane rd/api-lock-names), answered by pair
        const { scripts } = (await request.json()) as {
          scripts: { codeHash: string; hashType: string }[];
        };
        return HttpResponse.json(
          Object.fromEntries(
            scripts.map(({ codeHash, hashType }) => [
              scriptLookupKey(codeHash, hashType),
              { codeHash, name: NAMES[scriptLookupKey(codeHash, hashType)] ?? 'Unknown' },
            ])
          )
        );
      })
    );
    const { container } = render(<FiberChannelDetailPage />);
    const nav = screen.getByRole('navigation', { name: 'Breadcrumb' });
    expect(within(nav).getByRole('link', { name: 'Fiber' })).toHaveAttribute(
      'href',
      '/mainnet/fiber/channels'
    );
    // wave A's ask 5 (one rule: a separator keeps with the word before it): the slash and the space
    // before it are one held unit after the crumb before, so a wrapped line never opens with "/"
    // re-pinned (lane C6's second fix round, T2): the slash inside the crumb's link, held to its last
    // character
    expect([...nav.querySelectorAll('[data-separator]')].map((u) => u.textContent)).toEqual([
      'r /',
    ]);
    expect(nav.querySelector('[data-separator] .text-text-ghost')).toHaveTextContent('/');
    expect(nav).toHaveTextContent(/^Fiber \/ channels$/);
    expect(screen.getByRole('heading', { level: 1, name: 'Fiber channel' })).toHaveClass(
      'text-entity'
    );
    expect(await screen.findByText(fullText('force-closed · settled'))).toBeInTheDocument();
    // PB-06 / PA-32: the board's h1 is an entity h1, one type step smaller below md (30 → 26 px).
    expect(screen.getByRole('heading', { level: 1, name: 'Fiber channel' })).toHaveClass(
      'text-entity',
      'max-md:text-index'
    );
    // Consistency plan C1: the tab names the page.
    await waitFor(() =>
      expect(document.title).toMatch(/^0x[0-9a-f]{4}…[0-9a-f]{4} · Fiber channel · CKBadger$/)
    );
    // no jade uppercase eyebrow (FF-C6)
    expect(screen.queryByText(/on-chain channel/i)).toBeNull();
    expect(await screen.findAllByText('Fiber Funding Lock')).not.toHaveLength(0);
    expect(screen.getAllByText('Fiber Commitment Lock').length).toBeGreaterThan(0);
    // B4 fix round (re-pinned on purpose): the default lock is named beside no owner, the tiles'
    // included (it was written beside every default-lock owner)
    expect(screen.queryAllByText('Default Lock')).toHaveLength(0);
    expect(screen.getByRole('heading', { name: /^1 · Open/ })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^2 · Force close/ })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^3 · Settle/ })).toBeInTheDocument();
    // the tier-2 witnesses row reads the step's own transaction (sizes and fee)
    expect(
      await screen.findByText(
        fullText('2 witnesses, 85, 85 B · fee 920 shannons, from outside inputs')
      )
    ).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /^2 · Force close/ })).toHaveTextContent(
      'epoch 11,639 · 836 / 1,434'
    );
    // hierarchy v3 (F2): one hero section, tier 1 within the prose budget, the story in tier 2
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    expect(screen.getByRole('region', { name: 'Fiber channel' })).toBeInTheDocument();
    expectTier1Budget(container, { maxProseBlocks: 3, maxChars: 160 });
    const tier2 = container.querySelector('[data-tier="2"]') as HTMLElement;
    expect(within(tier2).getByTestId('channel-summary')).toBeInTheDocument();
    // the force close's step keeps one caption; what its wait is for is said in tier 2
    expect(
      screen.getByText('One side posted the commitment: the last state both had signed.')
    ).toBeInTheDocument();
    expect(tier2).toHaveTextContent(
      'A force close moves the funding cell to a commitment lock with a wait of 6 epochs, so the other side can answer with a newer state.'
    );
  });
});

// Polish 2026-11-26, M1 step 4 (finding 1.2): the board was drawn with the evidence still on its
// way; its sections grew under the first screen and pushed the evidence tier down.
describe('Fiber channel page while its evidence is on its way', () => {
  // Lane A3: the route warms the channel, then its evidence; the page then draws at once on them.
  it('draws at once on its warmed first reads, each asked once', async () => {
    server.use(
      http.get('/api/:network/v1/fiber/channels/:id', () => HttpResponse.json(fixture.channel)),
      http.get('/api/:network/v1/fiber/channels/:id/evidence', () =>
        HttpResponse.json(fixture.evidence)
      )
    );
    const asked = askedRequests(server);
    await renderWarmed(firstReads, { id }, <FiberChannelDetailPage />);
    expect(screen.queryByText('Loading channel evidence…')).toBeNull();
    expect(screen.getByText(fullText('force-closed · settled'))).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(asked.filter((a) => a.startsWith('/fiber/channels/'))).toEqual([
      `/fiber/channels/${id}`,
      `/fiber/channels/${id}/evidence`,
    ]);
    expect(askedTwice(asked)).toEqual([]);
  });

  it('draws the board once the channel and its evidence have both answered', async () => {
    let answerEvidence!: () => void;
    const evidenceAnswered = new Promise<void>((done) => {
      answerEvidence = done;
    });
    server.use(
      http.get('/api/:network/v1/fiber/channels/:id', () => HttpResponse.json(fixture.channel)),
      http.get('/api/:network/v1/fiber/channels/:id/evidence', async () => {
        await evidenceAnswered;
        return HttpResponse.json(fixture.evidence);
      })
    );
    render(<FiberChannelDetailPage />);
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.getByText('Loading channel evidence…')).toBeInTheDocument();
    expect(screen.queryByText(fullText('force-closed · settled'))).toBeNull();
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    answerEvidence();
    expect(await screen.findByText(fullText('force-closed · settled'))).toBeInTheDocument();
    expect(screen.queryByText('Loading channel evidence…')).toBeNull();
    expect(screen.getAllByRole('heading', { level: 1, name: 'Fiber channel' })).toHaveLength(1);
  });
});

// Polish 2026-11-26, lane A follow-up C (finding 1.2): each step drew its transaction whole as its
// own reads answered, pushing the steps after it down one after the other; they are drawn
// together once every step's have answered.
describe('Fiber channel page: the steps’ transactions', () => {
  it('draws every step’s transaction in the same render, once all have answered', async () => {
    const txs = fixture.transactions as Record<string, Record<string, unknown>>;
    const [first, ...later] = Object.keys(txs);
    let openLater!: () => void;
    const laterAnswered = new Promise<void>((done) => {
      openLater = done;
    });
    server.use(
      http.get('/api/:network/v1/fiber/channels/:id', () => HttpResponse.json(fixture.channel)),
      http.get('/api/:network/v1/fiber/channels/:id/evidence', () =>
        HttpResponse.json(fixture.evidence)
      ),
      http.get('/api/:network/v1/transactions/:hash/detail', async ({ params }) => {
        const hash = String(params.hash);
        if (later.includes(hash)) await laterAnswered;
        return HttpResponse.json(txs[hash]);
      }),
      http.post('/api/:network/v1/scripts/lookup', async ({ request }) => {
        const { scripts } = (await request.json()) as {
          scripts: { codeHash: string; hashType: string }[];
        };
        return HttpResponse.json(
          Object.fromEntries(
            scripts.map(({ codeHash, hashType }) => [
              scriptLookupKey(codeHash, hashType),
              { codeHash, name: NAMES[scriptLookupKey(codeHash, hashType)] ?? 'Unknown' },
            ])
          )
        );
      })
    );
    render(<FiberChannelDetailPage />);
    expect(await screen.findByText(fullText('force-closed · settled'))).toBeInTheDocument();
    expect(first).toBeDefined();
    // the first step's transaction has answered; the others have not: every step is held
    await new Promise((r) => setTimeout(r, 100));
    const loading = () => screen.queryAllByText(/^Loading the .* transaction…$/);
    expect(loading()).toHaveLength(3);
    openLater();
    await waitFor(() => expect(loading()).toHaveLength(0));
  });
});

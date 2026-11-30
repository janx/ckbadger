import { fullText } from '@/__tests__/utils/full-text';
// Re-pinned on purpose (lists lane P3, the link-look gate): the ways on are ways onward, their
// arrow the look's (they typed "← "), so each is found by its words.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import defaultTheme from 'tailwindcss/defaultTheme';
import { MemoryRouter } from 'react-router-dom';
import { render as bareRender } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { QueryClientProvider } from '@tanstack/react-query';
import {
  createTestQueryClient,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@/__tests__/utils/test-utils';
import { networkStatsFixture } from '@/__tests__/msw/handlers';
import { server } from '@/__tests__/msw/server';
import { parsed, SEAL_INKS } from '@/__tests__/utils/seals';
import { drawSeal, type SealId } from '@/lib/seal/stones';
import { CrashPage } from '@/components/crash-page';
import { ErrorBoundary } from '@/components/error-boundary';
import { ERROR_PAGE_LAYOUT, ErrorPageShell } from '@/components/error-page-shell';
import { inkOf } from '@/__tests__/utils/ink-role';
import { displayAt, textRunPx, wrapsAt } from '@/__tests__/utils/tailwind-box';
import { WIDEST_BLOCK_NUMBER } from '@/lib/list-bounds';
import { clippingAncestors } from '@/__tests__/utils/copy-answer';
import { INDEXER, olderAnswer, syncStatusOf } from '@/__tests__/utils/sync-status';

/**
 * The frame's content box at a window `width` (lane K, 4.9): the site's `container` as
 * ERROR_PAGE_LAYOUT.frame states it, centred, its padding inside: where the text column starts and
 * how wide it is.
 */
function frameAt(width: number): { left: number; inner: number } {
  const { widths, gutters } = ERROR_PAGE_LAYOUT.frame;
  const box = [...widths].reverse().find((w) => width >= w.from)?.px ?? width;
  const gutter = [...gutters].reverse().find((g) => width >= g.from)!.px;
  return { left: (width - box) / 2 + gutter, inner: box - 2 * gutter };
}

vi.mock('@/src/navigation', async () => await vi.importActual('@/src/navigation'));

const API = '/api/:network/v1';
/**
 * The tip as MSW's `/statistics/network` names it: #1,000,000, this hash (32 lowercase bytes) and
 * 5 transactions — the same block MSW's `/blocks/:id` serves.
 */
const TIP_HASH = '0xabc123def456789012345678901234567890123456789012345678901234abcd';
const VERSE = [
  'no page at this path.',
  'the chain was not asked; nothing on it is lost.',
  "honey badger don't care.",
] as const;
const VERSE_NAME = VERSE.join(' ');

describe('ErrorPageShell', () => {
  it('is the verse in the voice: the h1 as three comment lines, the eyebrow and the path, no card', () => {
    const path = '/tx/' + 'a'.repeat(128);
    render(
      <ErrorPageShell status="Not found · 404" path={path} verse={VERSE} contextSafe>
        <span>the ways on</span>
      </ErrorPageShell>
    );
    const verse = screen.getByRole('heading', { level: 1, name: VERSE_NAME });
    expect(verse).toHaveClass('comment', 'comment-lg');
    expect(verse).not.toHaveAttribute('style');
    expect(Array.from(verse.querySelectorAll('[data-comment-line]'), (l) => l.textContent)).toEqual(
      [...VERSE]
    );
    // the sign's tubes are gone
    expect(document.querySelector('[data-tube], [data-sign], .sign')).toBeNull();
    const eyebrow = screen.getByText(fullText('Not found · 404'));
    expect(eyebrow).toHaveClass('eyebrow');
    // the eyebrow line is a prompt: the cinnabar square before it
    expect(eyebrow.previousElementSibling).toHaveClass('section-mark');
    expect(screen.getByText(path)).toHaveClass('break-all');
    expect(screen.getByText('the ways on').parentElement).toHaveClass('error-facts');
    expect(screen.getByRole('main').parentElement).toHaveClass('overflow-x-hidden');
    expect(screen.queryByRole('contentinfo')).toBeNull();
    // provider-safe: no query client, so no tip to read and no seal; no canvas, no night
    expect(screen.queryByTestId('error-seal')).toBeNull();
    expect(document.querySelector('[data-seal], [data-hash-seal]')).toBeNull();
    expect(document.querySelector('canvas, .error-night')).toBeNull();
    // a whole screen ends on the empty prompt, as the frame's pages do
    expect(screen.getAllByTestId('prompt-end')).toHaveLength(1);
  });

  it('the eyebrow says what it means while the pointer is on it', () => {
    render(
      <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE} contextSafe>
        <span>facts</span>
      </ErrorPageShell>
    );
    const eyebrow = screen.getByText(fullText('Not found · 404'));
    fireEvent.pointerEnter(eyebrow);
    expect(eyebrow).toHaveTextContent('You are (not) here');
    fireEvent.pointerLeave(eyebrow);
    expect(eyebrow).toHaveTextContent('Not found · 404');
  });

  // The seals by kind (C5): the newest block's square stone, its transactions counted in rods, in
  // place of the old brush seal of its hash.
  // Re-pinned on purpose (readability R6): the stone stands in its own place clear of the text,
  // 256 px (it was 469, behind the verse), main no longer isolates a stack for it, and the caption
  // under it says no place ("behind: " went); renamed: "presses the newest block's seal behind
  // the verse".
  it('with providers it presses the newest block’s seal in its own place: the tip block’s stone, once', async () => {
    render(
      <MemoryRouter initialEntries={['/mainnet/nowhere']}>
        <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
          <span>facts</span>
        </ErrorPageShell>
      </MemoryRouter>
    );
    const seal = await screen.findByTestId('error-seal');
    // the drawing is a lazy chunk: the seal library is not in the entry
    await waitFor(() => expect(seal.querySelector('[data-seal] svg')).not.toBeNull());
    // decoration beside the text: hidden from the reader, who has the caption
    expect(seal).toHaveAttribute('aria-hidden', 'true');
    expect(seal).toHaveClass('error-seal');
    // one seal on the page, the stone and not the old hash seal
    expect(document.querySelectorAll('[data-seal]')).toHaveLength(1);
    expect(document.querySelector('[data-hash-seal]')).toBeNull();
    const drawn = seal.querySelector<HTMLElement>('[data-seal]')!;
    expect(seal.firstElementChild).toBe(drawn);
    expect(drawn).toHaveAttribute('data-seal', 'block');
    expect(drawn).toHaveAttribute('data-seal-form', 'page');
    expect(drawn).toHaveAttribute('data-seal-state', 'pressed');
    // the tip as the vitals carry it: its hash and its 5 transactions, drawn 256 px square (the
    // room beside the text column at 1280; it was 469, the area of the old 306 × 720 brush seal),
    // pressed −3° (the not-found board's hand)
    const id: SealId = { kind: 'block', hash: TIP_HASH, txs: 5 };
    expect(drawn.innerHTML).toBe(
      parsed(
        drawSeal(id, { form: 'page', height: 256, state: 'pressed', ...SEAL_INKS, tilt: -3 }).svg
      )
    );
    const svg = drawn.querySelector('svg')!;
    expect(svg).toHaveAttribute('aria-label', 'Block seal 0xabc123de, 5 transactions');
    expect(svg).toHaveAttribute('width', '256');
    expect(svg).toHaveAttribute('height', '256');
    // in the cinnabar mark, pressed a little askew; faint is the CSS's (--m-seal-press)
    expect(drawn.innerHTML).toContain('var(--c-mark)');
    expect(drawn.innerHTML).not.toContain('var(--c-rouge)');
    expect(svg.getAttribute('style')).toBe('transform: rotate(-3deg)');
    // the seal sits in main, in the page's flow; nothing is stacked under the text
    expect(screen.getByRole('main')).toContainElement(seal);
    expect(screen.getByRole('main')).not.toHaveClass('isolate');
    // the caption under the stone names the block, as a link, and its hash
    const caption = document.querySelector('[data-seal-caption]') as HTMLElement;
    expect(caption.tagName).toBe('FIGCAPTION');
    expect(caption.parentElement).toBe(seal.parentElement);
    expect(caption).toHaveTextContent(
      /^the seal of the newest block, #1,000,000 · 0xabc123de…34abcd$/
    );
    // R4 (UI review 2026-11-14, U-08): a caption is information, in the dim ink, never the ghost
    expect(caption).toHaveClass('text-text-dim', 'text-meta');
    expect(caption).not.toHaveClass('text-text-ghost');
    expect(within(caption).getByRole('link', { name: '#1,000,000' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/1000000'
    );
    // readability ruling R3: the caption is a note, quiet; the block's link and its hash in it are
    // a link and a value, the reading ink
    expect(inkOf(within(caption).getByRole('link', { name: '#1,000,000' }))).toBe('text-text');
    expect(inkOf(within(caption).getByText('0xabc123de…34abcd'))).toBe('text-text');
    // BRIEF-roles-rest part B: a link is never 12 px, and the hash beside it is a value with it:
    // both 13 px in the caption's 12 px (they took its text-meta)
    expect(
      within(caption).getByRole('link', { name: '#1,000,000' }).closest('.text-small')
    ).not.toBeNull();
    expect(within(caption).getByText('0xabc123de…34abcd').closest('.text-small')).not.toBeNull();
    // no WebGL, no CSS night, no 256 squares
    expect(document.querySelector('canvas, .error-night, .error-night-bits')).toBeNull();
  });

  it('presses no seal when the vitals cannot be read: the verse stands alone, no hash made up', async () => {
    server.use(
      http.get(`${API}/statistics/network`, () =>
        HttpResponse.json({ error: 'upstream down' }, { status: 502 })
      )
    );
    const client = createTestQueryClient();
    bareRender(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={['/mainnet/nowhere']}>
          <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
            <span>facts</span>
          </ErrorPageShell>
        </MemoryRouter>
      </QueryClientProvider>
    );
    await waitFor(() => expect(client.getQueryState(['network-stats'])?.status).toBe('error'));
    expect(screen.queryByTestId('error-seal')).toBeNull();
    expect(document.querySelector('[data-seal], [data-hash-seal], [data-seal-caption]')).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: VERSE_NAME })).toBeInTheDocument();
  });

  // Round 3 of lane "rvom harvest, no re-sync", item 5 (the reader's F8 gap): the vitals of an API
  // older than the page (before 5efd8f73) carry no tip hash and no transaction count. The lead's
  // ruling: that is the page's state for no vitals, so no seal is pressed (none with an empty
  // hash), no caption names a block, and the verse stands.
  it('presses no seal when the vitals carry no tip hash or count (an API older than the page)', async () => {
    const { latestBlockHash, latestBlockTransactionsCount, ...older } = networkStatsFixture;
    expect([latestBlockHash, latestBlockTransactionsCount]).not.toContain(undefined);
    server.use(http.get(`${API}/statistics/network`, () => HttpResponse.json(older)));
    const client = createTestQueryClient();
    bareRender(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={['/mainnet/nowhere']}>
          <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
            <span>facts</span>
          </ErrorPageShell>
        </MemoryRouter>
      </QueryClientProvider>
    );
    await waitFor(() => expect(client.getQueryState(['network-stats'])?.status).toBe('success'));
    expect(screen.queryByTestId('error-seal')).toBeNull();
    expect(document.querySelector('[data-seal], [data-hash-seal], [data-seal-caption]')).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: VERSE_NAME })).toBeInTheDocument();
  });

  it('presses no seal before the vitals name a tip', () => {
    server.use(http.get(`${API}/statistics/network`, () => new Promise<never>(() => {})));
    render(
      <MemoryRouter initialEntries={['/mainnet/nowhere']}>
        <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
          <span>facts</span>
        </ErrorPageShell>
      </MemoryRouter>
    );
    expect(screen.queryByTestId('error-seal')).toBeNull();
    expect(document.querySelector('[data-seal], [data-seal-caption]')).toBeNull();
  });

  // Review ruling D10: the vitals carry the tip's hash and transaction count (from the tip header
  // `/statistics/network` already reads), so the page asks for nothing of its own — it used to
  // fetch the whole block detail at every new tip to draw one stone.
  it('draws the seal from the vitals alone and never asks for the tip’s block', async () => {
    const hash = `0x${'cd'.repeat(32)}`;
    server.use(
      http.get(`${API}/statistics/network`, () =>
        HttpResponse.json({
          ...networkStatsFixture,
          latestBlock: 42,
          latestBlockHash: hash,
          latestBlockTransactionsCount: 7,
        })
      )
    );
    const blockRequests: string[] = [];
    server.use(
      http.get(`${API}/blocks/:id`, ({ request }) => {
        blockRequests.push(new URL(request.url).pathname);
        return new Promise<never>(() => {});
      })
    );
    render(
      <MemoryRouter initialEntries={['/mainnet/nowhere']}>
        <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
          <span>facts</span>
        </ErrorPageShell>
      </MemoryRouter>
    );
    const seal = await screen.findByTestId('error-seal');
    await waitFor(() => expect(seal.querySelector('[data-seal] svg')).not.toBeNull());
    const drawn = seal.querySelector<HTMLElement>('[data-seal]')!;
    expect(drawn.innerHTML).toBe(
      parsed(
        drawSeal(
          { kind: 'block', hash, txs: 7 },
          { form: 'page', height: 256, state: 'pressed', ...SEAL_INKS, tilt: -3 }
        ).svg
      )
    );
    const caption = document.querySelector('[data-seal-caption]') as HTMLElement;
    expect(caption).toHaveTextContent(/^the seal of the newest block, #42 · 0xcdcdcdcd…cdcdcd$/);
    expect(within(caption).getByRole('link', { name: '#42' })).toHaveAttribute(
      'href',
      '/mainnet/blocks/42'
    );
    expect(blockRequests).toEqual([]);
  });

  // Lane "rvom harvest, no re-sync", round 5: the caption called the vitals' tip "the newest block"
  // while the indexer had stopped 1,985 blocks short of the node. It says so only while the API's
  // verdict is that its indexer writes at the tip; otherwise the block is "the newest block
  // indexed", which is always so: behind the node, not writing, or not known (an older API).
  it('calls the tip the newest block only while the indexer writes at the tip', async () => {
    const cases = [
      ['the newest block', syncStatusOf('synced', INDEXER.running, 0, 1_000_000)],
      ['the newest block indexed', syncStatusOf('bulk', INDEXER.running, 1_985, 1_000_000)],
      ['the newest block indexed', syncStatusOf('stalled', INDEXER.stopped, 1_985, 1_000_000)],
      ['the newest block indexed', syncStatusOf('stalled', INDEXER.silent, 0, 1_000_000)],
      ['the newest block indexed', syncStatusOf('stalled', INDEXER.none, 150, 1_000_000)],
      [
        'the newest block indexed',
        olderAnswer(syncStatusOf('synced', INDEXER.running, 0, 1_000_000)),
      ],
    ] as const;
    for (const [words, syncStatus] of cases) {
      server.use(
        http.get(`${API}/statistics/network`, () =>
          HttpResponse.json({ ...networkStatsFixture, syncStatus })
        )
      );
      const { unmount } = render(
        <MemoryRouter initialEntries={['/mainnet/nowhere']}>
          <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
            <span>facts</span>
          </ErrorPageShell>
        </MemoryRouter>
      );
      await screen.findByTestId('error-seal');
      const caption = document.querySelector('[data-seal-caption]') as HTMLElement;
      expect(
        caption,
        `${syncStatus.syncMode} ${syncStatus.indexer?.state ?? 'older API'}`
      ).toHaveTextContent(new RegExp(`^the seal of ${words}, #1,000,000 · 0xabc123de…34abcd$`));
      unmount();
    }
  });

  // Re-pinned on purpose (readability R6): the stone took about the area of the old brush seal
  // behind the verse, 0.65 of main's height (`height: min(65%, 65svh, calc(100vw - 32px))`);
  // standing in its own place it is shown at the size it is drawn, 256 px, the room beside the
  // text column at 1280 (the R6 tests below), and the CSS sets no size (renamed: "sizes the stone
  // from the first screen").
  it('shows the stone at the size it is drawn, faint, with no size of its own in the CSS', () => {
    const css = readFileSync(resolve(__dirname, '../../app/globals.css'), 'utf-8');
    const rule = (selector: string) => {
      const at = css.indexOf(`\n${selector} {`);
      expect(at).toBeGreaterThan(-1);
      return css.slice(at, css.indexOf('}', at));
    };
    expect(rule('.error-seal')).toContain('opacity: var(--m-seal-press);');
    expect(rule('.error-seal > [data-seal],\n.error-seal svg')).toContain('display: block;');
    expect(css.slice(css.indexOf('\n.error-seal {'))).not.toMatch(
      /^\.error-seal[^{]*\{[^}]*(height|width):/m
    );
    // the old hash seal's rule is gone with it
    expect(css).not.toContain('[data-hash-seal]');
  });

  it('the crash page: the thought of the failed transition, the error in red, one footer, and no claim about the chain', () => {
    // drawn in place of the frame (the frame route's boundary): its own header and footer
    render(
      <MemoryRouter initialEntries={['/mainnet/fiber/channels/0x01']}>
        <CrashPage message="TypeError: missing channel output" standalone />
      </MemoryRouter>
    );
    // its own words, in the voice; the 404's meme is not quoted here
    const verse = screen.getByRole('heading', {
      level: 1,
      name: 'the chain keeps what succeeded. this did not.',
    });
    expect(verse).toHaveClass('comment', 'comment-lg');
    expect(screen.queryByText(/honey badger/)).toBeNull();
    expect(screen.getByText(fullText('Error · not a 404'))).toHaveClass('eyebrow');
    expect(screen.getByRole('alert')).toHaveTextContent('✗ TypeError: missing channel output');
    // re-pinned (lane C6's fix round): in the facts the route breaks anywhere, so the dot that
    // closes it is held to its last character, inside it (a break at its end opened a line with it)
    expect(screen.getAllByText('/mainnet/fiber/channels/0x01')).toHaveLength(1);
    // the facts wrap between words; only the route, one long token, breaks anywhere
    const route = screen.getByText(fullText('/mainnet/fiber/channels/0x01 ·'));
    expect(route.querySelector('[data-separator]')).toHaveTextContent(/^1 ·$/);
    expect(route).toHaveClass('break-all');
    expect(route.parentElement).not.toHaveClass('break-all');
    // re-pinned (lane C6's fix round): the route is the first fact of the facts' run, in its box;
    // the line that holds the run wraps anywhere a word is wider than it
    expect(route.parentElement).toHaveAttribute('data-fact');
    expect(route.closest('[data-facts]')!.parentElement).toHaveClass('[overflow-wrap:anywhere]');
    expect(
      screen.getByText(
        'the chain was not checked in this view — this says nothing about what it holds'
      )
    ).toBeInTheDocument();
    expect(
      screen.queryByText(/nothing is wrong with the chain|reloading will not mend/i)
    ).toBeNull();
    expect(screen.getByRole('button', { name: '↻ try again' })).toBeInTheDocument();
    // re-pinned on purpose (lane c2-chain): the copy is the library's CopyButton, the board's one
    // icon at the end of the facts it copies, named for a screen reader (it was a word in the
    // actions' line, "→ copy details for a bug report")
    // Re-pinned again (lane c2-finish, item 4): the one copy that is an action with a purpose, not
    // an id's, so its words stand on screen beside the icon (they were only its accessible name)
    const copy = screen.getByRole('button', { name: 'copy details for a bug report' });
    expect(copy).toHaveTextContent(/^copy details for a bug report$/);
    // lane c2-finish, rulings round 1: the copy's answer stands out of the line's flow under its
    // box. The crash page's own boxes clip (its main, overflow-hidden; its root, overflow-x-hidden),
    // so the answer stays inside them by their padding: it reaches 24 px under the box (a 4 px gap,
    // a 12 px line at 1.5 and its 1 px frame) inside the text column's 40 px of bottom padding,
    // and never past the box's right edge or the page's left edge, inside the 16 px side padding
    const status = within(copy.parentElement!).getByRole('status');
    expect(status).toHaveClass('absolute', 'top-full', 'mt-1', 'text-meta');
    expect(clippingAncestors(copy)).toEqual(['<main> overflow-hidden', '<div> overflow-x-hidden']);
    // re-pinned (lane K, 4.9): the frame's container gives the side padding
    expect(copy.closest('[data-error-layout]')).toHaveClass('container', 'pb-10');
    expect(
      screen.getByText(
        'the chain was not checked in this view — this says nothing about what it holds'
      ).parentElement
    ).toContainElement(copy);
    // the way on beside "try again" (the header names the same page too): a way onward
    const ways = screen.getByRole('button', { name: /try again/ }).parentElement!;
    expect(within(ways).getByRole('link', { name: /^Fiber\ channels/ })).toHaveAttribute(
      'href',
      '/mainnet/fiber/channels'
    );
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    expect(document.querySelector('canvas, .error-night')).toBeNull();
  });

  // Visual finish V6: in the frame (the default) the frame draws the header and the footer; the
  // shell draws neither and fills what the header leaves (flex-1, not a whole screen).
  it('in the frame: no header and no footer of its own, and it fills what the header leaves', () => {
    render(
      <MemoryRouter initialEntries={['/mainnet/fiber/channels/0x01']}>
        <CrashPage message="TypeError: missing channel output" />
      </MemoryRouter>
    );
    expect(screen.getByRole('alert')).toHaveTextContent('✗ TypeError: missing channel output');
    expect(screen.queryByRole('banner')).toBeNull();
    expect(screen.queryByRole('contentinfo')).toBeNull();
    const shell = screen.getByRole('main').parentElement!;
    expect(shell).toHaveClass('flex-1');
    expect(shell).not.toHaveClass('min-h-screen');
  });

  it('drawn in place of the frame: its own header and footer, once each, a whole screen', () => {
    render(
      <MemoryRouter initialEntries={['/mainnet/fiber/channels/0x01']}>
        <CrashPage message="TypeError: missing channel output" standalone />
      </MemoryRouter>
    );
    expect(screen.getAllByRole('banner')).toHaveLength(1);
    expect(screen.getAllByRole('contentinfo')).toHaveLength(1);
    const shell = screen.getByRole('main').parentElement!;
    expect(shell).toHaveClass('min-h-screen');
    expect(shell).not.toHaveClass('flex-1');
  });

  it('renders a provider-safe fallback when the app itself throws', () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});
    function ThrowingChild(): never {
      throw new Error('block 12: invalid DAO field');
    }
    try {
      bareRender(
        <ErrorBoundary>
          <ThrowingChild />
        </ErrorBoundary>
      );
      expect(screen.getByRole('alert')).toHaveTextContent('block 12: invalid DAO field');
      expect(screen.getByRole('link', { name: /^back\ to\ the\ explorer/ })).toHaveAttribute(
        'href',
        '/mainnet'
      );
      expect(screen.queryByRole('navigation', { name: 'Main navigation' })).toBeNull();
      expect(document.querySelector('canvas, .error-night')).toBeNull();
      // above every provider: no tip to read, so the verse stands without a seal
      expect(document.querySelector('[data-seal], [data-hash-seal]')).toBeNull();
      expect(
        screen.getByRole('heading', {
          level: 1,
          name: 'the chain keeps what succeeded. this did not.',
        })
      ).toBeInTheDocument();
      expect(screen.getByRole('link', { name: 'CKBadger home' })).toHaveAttribute('href', '/');
    } finally {
      consoleError.mockRestore();
    }
  });

  it('copies exact error context without inventing a chain tip', async () => {
    const oldClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });
    try {
      render(
        <MemoryRouter initialEntries={['/mainnet/tx/0xabc']}>
          <CrashPage message="block 12: invalid DAO field" />
        </MemoryRouter>
      );
      // re-pinned (lane c2-chain): the library's CopyButton, its answer `copied` beside it (was a
      // word action whose status said "error details copied.")
      fireEvent.click(screen.getByRole('button', { name: 'copy details for a bug report' }));
      await waitFor(() =>
        expect(within(screen.getByRole('main')).getByRole('status')).toHaveTextContent(/^copied$/)
      );
      expect(writeText).toHaveBeenCalledWith(
        expect.stringContaining('Error: block 12: invalid DAO field')
      );
      expect(writeText).toHaveBeenCalledWith(expect.stringContaining('Page: /mainnet/tx/0xabc'));
      expect(writeText).toHaveBeenCalledWith(expect.stringContaining('Network: mainnet'));
      expect(writeText).toHaveBeenCalledWith(
        expect.stringContaining('Chain tip: not checked in this error view')
      );
    } finally {
      if (oldClipboard) Object.defineProperty(navigator, 'clipboard', oldClipboard);
      else Reflect.deleteProperty(navigator, 'clipboard');
    }
  });
});

// Readability ruling R6 (the review: by night the stone lay under the verse and the facts, its red
// strokes through their glyphs): the newest block's seal stands clear of the text column at every
// width. jsdom does not lay out, so the boxes are the page's own layout constants
// (ERROR_PAGE_LAYOUT), tied below to the classes and the drawing that make them, and the
// arithmetic is done here at the five widths the lead measures: 1280, 1024, 640, 390, 360.
describe('the pressed seal stands clear of the text column (readability R6)', () => {
  const { besideFrom, textColumnPx, sealGapPx, sealPx, sealTilt } = ERROR_PAGE_LAYOUT;
  const WIDTHS = [1280, 1024, 640, 390, 360] as const;
  interface Box {
    left: number;
    right: number;
    top: number;
    bottom: number;
  }
  // re-pinned on purpose (lane K, 4.9): the page stands in the site's frame, `container`, centred
  // with its padding (it had gutters of its own, 16 / 32 / 96, so its text stood at x = 96 where
  // the header and the footer stand at 104): `frameAt`
  /** How far a square of `side` turned by `tilt` degrees draws past its box on every side. */
  const turnedPast = (side: number, tilt: number) => {
    const turn = (Math.abs(tilt) * Math.PI) / 180;
    return (side * (Math.cos(turn) + Math.sin(turn)) - side) / 2;
  };
  const meet = (a: Box, b: Box) =>
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
  /**
   * The text column's box and the stone's drawn box at a window width, px from the column's top
   * left corner on the page, for a column `textHeight` tall (whatever its words make it).
   */
  function boxes(width: number, textHeight: number) {
    const { left: gutter, inner } = frameAt(width);
    const beside = width >= besideFrom;
    const textWidth = beside ? Math.min(textColumnPx, inner - sealGapPx - sealPx) : inner;
    const text: Box = { left: gutter, right: gutter + textWidth, top: 0, bottom: textHeight };
    const x = beside ? gutter + textWidth + sealGapPx : gutter;
    const y = beside ? 0 : textHeight + sealGapPx;
    const past = turnedPast(sealPx, sealTilt);
    const seal: Box = {
      left: x - past,
      right: x + sealPx + past,
      top: y - past,
      bottom: y + sealPx + past,
    };
    return { gutter, inner, beside, text, seal };
  }
  const tenth = (px: number) => Math.round(px * 100) / 100;

  it('turned −3°, the 256 px stone draws 269.05 px across, 6.52 past its box on every side', () => {
    expect(tenth(sealPx + 2 * turnedPast(sealPx, sealTilt))).toBe(269.05);
    expect(tenth(turnedPast(sealPx, sealTilt))).toBe(6.52);
    // at 1280 the column, the gap and the stone stand inside what the frame leaves (re-pinned, lane
    // K: 1,232 with the container's 24 px; they were exactly 1,280 − 2 × 96)
    expect(textColumnPx + sealGapPx + sealPx).toBeLessThanOrEqual(frameAt(1280).inner);
    expect(frameAt(1440)).toEqual({ left: 104, inner: 1232 });
  });

  it.each(WIDTHS)(
    'at %i px the stone, as drawn, never meets the text column and stays on the page',
    (width) => {
      for (const textHeight of [80, 240, 480, 960]) {
        const { text, seal } = boxes(width, textHeight);
        expect(
          meet(text, seal),
          `${width} px: text column ${JSON.stringify(text)}, stone ${JSON.stringify(seal)}`
        ).toBe(false);
        expect(seal.left).toBeGreaterThanOrEqual(0);
        expect(seal.right).toBeLessThanOrEqual(width);
      }
    }
  );

  // The arithmetic per width, as the hand-back states it: the gutter, the room between the
  // gutters, where the stone stands, the text column across, the stone's drawn box across, and the
  // clear space between the column and the drawn stone (across beside it, down below it).
  it('states the boxes at each width', () => {
    const rows = WIDTHS.map((width) => {
      const { gutter, inner, beside, text, seal } = boxes(width, 240);
      return {
        width,
        gutter,
        inner,
        stone: beside ? 'beside' : 'below',
        text: [text.left, text.right],
        drawn: [tenth(seal.left), tenth(seal.right)],
        clear: tenth(beside ? seal.left - text.right : seal.top - text.bottom),
      };
    });
    // re-pinned on purpose (lane K, 4.9): the frame's box (centred, its 16 / 24 px padding), as
    // the header's and the footer's (it was the page's own 96 / 32 px gutters)
    expect(rows).toEqual([
      {
        width: 1280,
        gutter: 24,
        inner: 1232,
        stone: 'beside',
        text: [24, 792],
        drawn: [849.48, 1118.52],
        clear: 57.48,
      },
      {
        width: 1024,
        gutter: 24,
        inner: 976,
        stone: 'below',
        text: [24, 1000],
        drawn: [17.48, 286.52],
        clear: 57.48,
      },
      {
        width: 640,
        gutter: 16,
        inner: 608,
        stone: 'below',
        text: [16, 624],
        drawn: [9.48, 278.52],
        clear: 57.48,
      },
      {
        width: 390,
        gutter: 16,
        inner: 358,
        stone: 'below',
        text: [16, 374],
        drawn: [9.48, 278.52],
        clear: 57.48,
      },
      {
        width: 360,
        gutter: 16,
        inner: 328,
        stone: 'below',
        text: [16, 344],
        drawn: [9.48, 278.52],
        clear: 57.48,
      },
    ]);
  });

  // The numbers above are the page's: its breakpoints are Tailwind's, its padding and grid classes
  // are these constants, the stone is drawn at sealPx and turned sealTilt, and it stands in the
  // page's flow, never pressed over the box that holds the text.
  it('lays the page out by those constants: the text column, then the stone in its own place', async () => {
    const css = readFileSync(resolve(__dirname, '../../app/globals.css'), 'utf-8');
    const at = css.indexOf('\n.error-seal {');
    expect(at, 'globals.css has no .error-seal rule').toBeGreaterThan(-1);
    const sealRule = css.slice(at, css.indexOf('}', at));
    // pressed over main's whole box (absolute, inset 0, z −1) it lay under every line of text
    expect(sealRule, 'the stone is pressed over main, which holds the text column').not.toMatch(
      /position:\s*absolute|inset:|z-index:/
    );
    expect(sealRule).toContain('opacity: var(--m-seal-press);');
    // the frame's model is the container's own (tailwind.config.ts), breakpoints and padding
    const { widths, gutters } = ERROR_PAGE_LAYOUT.frame;
    expect(widths.map((w) => w.from)).toEqual(
      (['sm', 'md', 'lg', 'xl'] as const).map((k) => Number.parseInt(defaultTheme.screens[k], 10))
    );
    expect(Number.parseInt(defaultTheme.screens.lg, 10)).toBe(gutters[1].from);
    expect(Number.parseInt(defaultTheme.screens.xl, 10)).toBe(besideFrom);
    render(
      <MemoryRouter initialEntries={['/mainnet/nowhere']}>
        <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
          <span>facts</span>
        </ErrorPageShell>
      </MemoryRouter>
    );
    const stone = await screen.findByTestId('error-seal');
    await waitFor(() => expect(stone.querySelector('[data-seal] svg')).not.toBeNull());
    const layout = screen.getByRole('main').querySelector<HTMLElement>('[data-error-layout]');
    expect(layout, 'the page has no layout of the text column and the stone').not.toBeNull();
    // re-pinned on purpose (lane K, 4.9): the site's frame, `container`, no padding of its own
    expect(layout).toHaveClass(
      'container',
      'mx-auto',
      'grid',
      'grid-cols-[minmax(0,1fr)]',
      `gap-y-${sealGapPx / 4}`,
      `xl:grid-cols-[minmax(0,${textColumnPx}px)_${sealPx}px]`,
      `xl:gap-x-${sealGapPx / 4}`
    );
    expect([...layout!.classList].some((c) => /(^|:)px-/.test(c))).toBe(false);
    // two places: the text column (the eyebrow, the verse, the facts), then the stone's
    const [text, figure] = Array.from(layout!.children) as HTMLElement[];
    expect(layout!.children).toHaveLength(2);
    expect(text).toHaveAttribute('data-error-text');
    expect(text).toContainElement(screen.getByRole('heading', { level: 1, name: VERSE_NAME }));
    expect(text).toContainElement(screen.getByText('facts'));
    expect(text).not.toContainElement(stone);
    expect(figure.tagName).toBe('FIGURE');
    expect(figure.firstElementChild).toBe(stone);
    // the stone's box is sealPx square before its drawing arrives, and drawn sealPx, turned
    expect(stone.style.width).toBe(`${sealPx}px`);
    expect(stone.style.height).toBe(`${sealPx}px`);
    const svg = stone.querySelector('svg')!;
    expect(svg).toHaveAttribute('width', String(sealPx));
    expect(svg).toHaveAttribute('height', String(sealPx));
    expect(svg.getAttribute('style')).toBe(`transform: rotate(${sealTilt}deg)`);
  });
});

// The coordinator's rule for the caption under the 404 seal: a line never starts with a separator.
// When the caption wraps, its " · " is never the first thing drawn on a line. The site has one
// owner for a separator between parts, Dotted (components/ui/phone-row.tsx: a separator belongs to
// the item after it, a line breaks before it, never after it, and it is not drawn where its item
// starts a line), so every "·" of the caption is a Dotted separator. jsdom lays nothing out: the
// caption's units are read from the rendered DOM (its words, and every box a line does not break
// inside: a nowrap run, an inline list), each box's display read at the window through
// tailwind-box (`displayAt`, as line-runs reads it), measured at the caption's own step, and set
// greedily on lines as wide as the caption's box at each window (ERROR_PAGE_LAYOUT: the stone's
// 256 px column from 1280, the room between the gutters below). A block-level box (a list drawn
// `flex`, not `inline-flex`) stands on lines of its own: it closes the line before it and the
// next unit starts a new one (review rules-tests SHOULD-3: the units were all read as inline, so a
// caption whose list had lost `inline` passed while Chrome drew it on a line of its own). What the
// reader cannot lay out it refuses: a block wider than its line, a box of any other display. The
// block number is counted at its widest (`WIDEST_BLOCK_NUMBER`), whatever the tip is.
describe('the caption under the 404 seal never opens a line with a separator', () => {
  const { besideFrom, sealPx } = ERROR_PAGE_LAYOUT;
  /** The caption's box at a window: the stone's column from xl, else the column's whole width. */
  const captionPx = (viewport: number) =>
    viewport >= besideFrom ? sealPx : frameAt(viewport).inner;
  /** The windows checked: the coordinator's four, and every width the caption wraps at today. */
  const VIEWPORTS = [320, 360, 390, 640, 1024, 1280, 1440] as const;

  interface Unit {
    /** The text drawn, the block number at its widest. */
    text: string;
    /**
     * Its width, each character at the step of the element that draws it (BRIEF-roles-rest part
     * B: the figures after the words are 13 px in the caption's 12 px, so a unit is not measured
     * at the caption's step alone), white space collapsed as `text` is.
     */
    px: number;
    /** A line may break before it (a space precedes it). */
    breakBefore: boolean;
    /** An inline Dotted list: one box on a line, its separators its own (hidden at a line start). */
    dotted: boolean;
    /** A block-level box: it stands on lines of its own. */
    block: boolean;
  }
  /** The block-level displays (line-runs' set): such a box opens and closes its own lines. */
  const BLOCK_LEVEL = new Set(['block', 'flex', 'grid', 'list-item', 'table']);
  /** The atomic inline displays: such a box stands on one line whole, its content never parts. */
  const ATOMIC = new Set(['inline-block', 'inline-flex', 'inline-grid', 'inline-table']);
  /** The block link: the one element whose text is counted at the widest block number. */
  const isBlockLink = (node: Node): node is HTMLAnchorElement =>
    node instanceof HTMLAnchorElement && /\/blocks\/\d+$/.test(node.getAttribute('href') ?? '');
  /** The text an element draws, the block link's number written at its widest. */
  // a run's closing mark drawn inside the block link (lane C6's second fix round, T2): its words
  const markIn = (link: Element): Element | null => link.querySelector('[data-mark-inside]');
  const drawn = (node: Node): string =>
    isBlockLink(node)
      ? WIDEST_BLOCK_NUMBER + (markIn(node)?.textContent ?? '')
      : node.nodeType === 3
        ? (node.textContent ?? '')
        : Array.from(node.childNodes).map(drawn).join('');
  /**
   * The width of what an element draws at a window: each character at its own element's step and
   * tracking (`textRunPx`), the block link's number at its widest, a run of white space one space
   * at the step of its first, and none at either end, as `drawn(…).replace(/\s+/g, ' ').trim()`.
   */
  const drawnPx = (node: Node, viewport: number): number => {
    const chars: { ch: string; px: number }[] = [];
    const walk = (n: Node, parent: Element) => {
      if (isBlockLink(n)) {
        for (const ch of WIDEST_BLOCK_NUMBER) chars.push({ ch, px: textRunPx(ch, n, viewport) });
        const mark = markIn(n);
        if (mark) walk(mark, mark);
        return;
      }
      if (n.nodeType === 3) {
        for (const ch of n.textContent ?? '')
          chars.push({ ch, px: textRunPx(/\s/.test(ch) ? ' ' : ch, parent, viewport) });
        return;
      }
      n.childNodes.forEach((c) => walk(c, n as Element));
    };
    walk(node, node.nodeType === 3 ? node.parentElement! : (node as Element));
    const collapsed = chars.filter(
      (c, i) => !(/\s/.test(c.ch) && i > 0 && /\s/.test(chars[i - 1].ch))
    );
    while (collapsed.length && /\s/.test(collapsed[0].ch)) collapsed.shift();
    while (collapsed.length && /\s/.test(collapsed[collapsed.length - 1].ch)) collapsed.pop();
    return collapsed.reduce((sum, c) => sum + c.px, 0);
  };
  /**
   * The caption's units in order at a window: words, and the boxes a line never breaks inside,
   * each element read by its display at the window (review rules-fixes-tests NOTE-4): a box hidden
   * there counts nothing; a separated list is one inline box (inline-flex) or a block; any other
   * atomic inline box (inline-block, inline-flex, …) and a nowrap run are one unit; the block link
   * alone is one unit at the widest number, and one that holds words is refused; any other block
   * is refused; an inline box is walked for its words.
   */
  function units(root: Element, viewport: number): Unit[] {
    const out: Unit[] = [];
    let space = false;
    const walk = (node: Node) => {
      if (node.nodeType === 3) {
        for (const piece of (node.textContent ?? '').split(/(\s+)/)) {
          if (piece === '') continue;
          if (/^\s+$/.test(piece)) space = true;
          else {
            out.push({
              text: piece,
              px: textRunPx(piece, node.parentElement!, viewport),
              breakBefore: space,
              dotted: false,
              block: false,
            });
            space = false;
          }
        }
        return;
      }
      const el = node as HTMLElement;
      const display = displayAt(el, viewport);
      // a box hidden at this window draws nothing: no word of it is on a line
      if (display === 'none') return;
      const block = BLOCK_LEVEL.has(display);
      const dotted = el.hasAttribute('data-dotted');
      if (dotted && !block && display !== 'inline-flex')
        throw new Error(
          `${viewport}: a separated list drawn ${display}, which the reader does not lay out`
        );
      if (isBlockLink(el)) {
        // a run's closing mark drawn inside the link (lane C6's second fix round, T2): the link
        // reads its number and that mark
        const mark = (el.querySelector('[data-mark-inside]')?.textContent ?? '').trim();
        const own = (el.textContent ?? '').trim();
        const number = own.slice(0, own.length - mark.length).trim();
        if (/\s/.test(number))
          throw new Error(
            `${viewport}: the block link holds words ("${own}"), the reader counts it as one number`
          );
        const words = mark === '' ? WIDEST_BLOCK_NUMBER : `${WIDEST_BLOCK_NUMBER} ${mark}`;
        out.push({
          text: words,
          px: textRunPx(words, el, viewport),
          breakBefore: space,
          dotted: false,
          block: false,
        });
        space = false;
        return;
      }
      if (dotted || ATOMIC.has(display) || !wrapsAt(el, viewport)) {
        const text = drawn(el).replace(/\s+/g, ' ');
        if (/^\s/.test(text)) space = true;
        out.push({
          text: text.trim(),
          px: drawnPx(el, viewport),
          breakBefore: space || block,
          dotted: dotted && !block,
          block,
        });
        space = /\s$/.test(text) || block;
        return;
      }
      if (block)
        throw new Error(
          `${viewport}: a ${display} box in the caption, which the reader does not lay out`
        );
      el.childNodes.forEach(walk);
    };
    root.childNodes.forEach(walk);
    return out;
  }
  /** The caption's lines at a window, greedily filled, each line's units. */
  function lines(caption: HTMLElement, viewport: number): Unit[][] {
    const width = captionPx(viewport);
    const px = (text: string) => textRunPx(text, caption, viewport);
    const out: Unit[][] = [[]];
    let x = 0;
    let closed = false;
    for (const unit of units(caption, viewport)) {
      const w = unit.px;
      if (w > width)
        throw new Error(`${viewport}: "${unit.text}" (${w} px) is wider than its ${width} px line`);
      const line = out[out.length - 1];
      const need = line.length === 0 ? w : (unit.breakBefore ? px(' ') : 0) + w;
      // a block-level box closes the line before it and the line it stands on
      if (line.length > 0 && (unit.block || closed || (x + need > width && unit.breakBefore))) {
        out.push([unit]);
        x = w;
      } else {
        line.push(unit);
        x += need;
      }
      closed = unit.block;
    }
    return out;
  }
  const text = (line: Unit[]) =>
    line.map((u, i) => (i > 0 && u.breakBefore ? ' ' : '') + u.text).join('');

  // The reader's self-tests (review rules-fixes-tests NOTE-4): three things it walked without
  // reading, none in the caption today, so it must read them or refuse them by name when one
  // arrives. Each on a small fixture caption at the caption's own step.
  describe('the reader of the caption’s units', () => {
    const fixture = (children: React.ReactNode) => {
      const { container } = bareRender(
        <figcaption className="text-text-dim text-meta">{children}</figcaption>
      );
      return container.firstElementChild as HTMLElement;
    };
    const texts = (root: Element, viewport: number) => units(root, viewport).map((u) => u.text);

    it('reads an atomic inline box that is not a list as one unit: its words never part', () => {
      for (const box of ['inline-block', 'inline-flex'])
        expect(
          texts(
            fixture(
              <>
                words <span className={box}>two words</span>
              </>
            ),
            390
          ),
          box
        ).toEqual(['words', 'two words']);
    });

    it('counts no word of a box hidden at the window', () => {
      const node = fixture(
        <>
          shown <span className="hidden md:inline">wide only</span>
        </>
      );
      expect(texts(node, 390)).toEqual(['shown']);
      expect(texts(node, 1024)).toEqual(['shown', 'wide', 'only']);
    });

    it('takes the block link alone for one unit at the widest number, never a box around it', () => {
      // the words beside the link stay words a line may break between
      expect(
        texts(
          fixture(
            <span>
              newest block <a href="/mainnet/blocks/5">#5</a>
            </span>
          ),
          390
        )
      ).toEqual(['newest', 'block', WIDEST_BLOCK_NUMBER]);
    });

    it('refuses a block link that holds words, which it would write as one number', () => {
      expect(() => units(fixture(<a href="/mainnet/blocks/5">block five</a>), 390)).toThrow(
        '390: the block link holds words ("block five"), the reader counts it as one number'
      );
    });
  });

  it('reads the caption’s list as one inline box, a line of its own when it is a block', async () => {
    const node = await caption();
    const list = node.querySelector('[data-dotted]')!;
    // the caption passes `inline`: the list is inline-flex at every window, never a block
    for (const viewport of VIEWPORTS) expect(displayAt(list, viewport)).toBe('inline-flex');
    expect(units(node, 640).map((u) => [u.text.slice(0, 11), u.dotted, u.block])).toEqual([
      ['the', false, false],
      ['seal', false, false],
      ['of', false, false],
      ['the', false, false],
      ['newest', false, false],
      ['block,', false, false],
      [WIDEST_BLOCK_NUMBER, true, false],
    ]);
  });

  async function caption(): Promise<HTMLElement> {
    render(
      <MemoryRouter initialEntries={['/mainnet/nowhere']}>
        <ErrorPageShell status="Not found · 404" path="/nowhere" verse={VERSE}>
          <span>facts</span>
        </ErrorPageShell>
      </MemoryRouter>
    );
    await screen.findByTestId('error-seal');
    return document.querySelector('[data-seal-caption]') as HTMLElement;
  }

  it.each(VIEWPORTS)('at %i px no line of the caption opens with a separator', async (viewport) => {
    const node = await caption();
    const opened = lines(node, viewport)
      .slice(1)
      .filter((line) => !line[0].dotted && line[0].text.startsWith('·'))
      .map((line) => text(line));
    expect(opened, `${viewport} px: a line opens with a separator`).toEqual([]);
  });

  it('draws every separator of the caption as Dotted’s, in the item after it', async () => {
    const node = await caption();
    const dots = Array.from(node.querySelectorAll('*')).filter((el) =>
      Array.from(el.childNodes).some((c) => c.nodeType === 3 && c.textContent!.includes('·'))
    );
    expect(dots.length).toBeGreaterThan(0);
    for (const dot of dots) {
      expect(dot).toHaveAttribute('data-dotted-separator');
      expect(dot.closest('[data-dotted-item]')).not.toBeNull();
    }
  });

  // Where the caption breaks, at the widest block number: the words (29 glyphs at 12 px, 208.8),
  // then "#99,999,999 · 0xabc123de…34abcd" as one box; one line from 456 px. Re-pinned on purpose
  // (BRIEF-roles-rest part B; the box was 31 glyphs at 12 px, 223.2, one line from 439.2): the
  // block link and its hash read at 13 px, the separator at the caption's 12, so the box is
  // 11 × 7.8 + 3 × 7.2 + 17 × 7.8 = 85.8 + 21.6 + 132.6 = 240 px, inside the stone's 256 px column
  // and a 288 px line at 320; the lines at every window stay as they were.
  it('breaks where the arithmetic says: before the block number, or nowhere', async () => {
    const node = await caption();
    const words = 'the seal of the newest block,';
    const figures = `${WIDEST_BLOCK_NUMBER} · 0xabc123de…34abcd`;
    expect(textRunPx(words, node, 1280)).toBeCloseTo(208.8, 10);
    const box = units(node, 1280).find((u) => u.dotted)!;
    expect(box.text).toBe(figures);
    // re-pinned (lane C6's second fix round, T2): the dot closes the block link inside it, at the
    // link's 13 px: 31 glyphs at 13 px, 241.8 (it was 240, the dot at the caption's 12); inside the
    // stone's 256 px column and a 288 px line at 320
    expect(box.px).toBeCloseTo(241.8, 10);
    const table = VIEWPORTS.map((viewport) => ({
      viewport,
      box: captionPx(viewport),
      lines: lines(node, viewport).map(text),
    }));
    const two = [words, figures];
    const one = [`${words} ${figures}`];
    expect(table).toEqual([
      { viewport: 320, box: 288, lines: two },
      { viewport: 360, box: 328, lines: two },
      { viewport: 390, box: 358, lines: two },
      // re-pinned (lane K, 4.9): the frame's boxes at 640 and 1024, 608 and 976 (576 and 832 with
      // the page's own gutters)
      { viewport: 640, box: 608, lines: one },
      { viewport: 1024, box: 976, lines: one },
      { viewport: 1280, box: 256, lines: two },
      { viewport: 1440, box: 256, lines: two },
    ]);
  });
});

import { fullText } from '@/__tests__/utils/full-text';
import { afterEach, describe, expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';
import { render, screen } from '@testing-library/react';
import { Pager } from '@/components/ui/pager';
import { inkOf, QUIET, READING } from '@/__tests__/utils/ink-role';
import { inFlowAt, targetHeightPx } from '@/__tests__/utils/tailwind-box';

/**
 * The pager of the controls board (gate D0′): words, not boxes, 13 px; where you are in the
 * reading ink, a way to go celadon, an end that cannot be taken quiet and not a control; nothing
 * for one page. Two modes behind one face — pages (`41–60 of 727 · 20 a page`, `← prev`,
 * `page 3 of 37`, `next →`) and a cursor in time (`← newer`, `older →`) — and the short list's own
 * forms (`all 8 branch switches ↓`, `next 50 ↓`). Every figure is the caller's, grouped.
 */
const text = (el: Element | null) => el?.textContent?.replace(/ /g, ' ') ?? null;

afterEach(() => vi.restoreAllMocks());

// Re-pinned on purpose (lane c2-finish, item 1): the pages mode takes a ranked page as
// lib/pagination.ts's rankedPageAt gives it — the page, its size, its rows (none past the end)
// and, where the response counts the rows, the count and the pages. Re-pinned again (lane
// cd-fixes-controls, items 1 and 2): its ways to go are the helper's too, `onPrevious` and
// `onNext`, each there or not (they were the caller's callbacks beside the response's `hasMore`,
// which a caller could pair with another page's response); a way that is not there is the quiet
// end; and a page with no rows (the list moved under the reader) says so where the range stood.
// The "nothing for one page" case moved to the helper, whose null it is (pagination.test, "draws
// nothing for a list on one page").
describe('Pager: pages', () => {
  const page3 = {
    page: 3,
    pageSize: 20,
    rows: { from: 41, to: 60 },
    count: { total: 727, pages: 37 },
  };
  const go = { onPrevious: () => {}, onNext: () => {} };

  it('says where the list is and goes either way: the board’s line', async () => {
    const user = userEvent.setup();
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    render(
      <Pager mode="pages" label="tokens" {...page3} onPrevious={onPrevious} onNext={onNext} />
    );
    const nav = screen.getByRole('navigation', { name: 'tokens' });
    expect(text(nav)).toBe('41–60 of 727 · 20 a page← prevpage 3 of 37next →');
    await user.click(screen.getByRole('button', { name: '← prev' }));
    await user.click(screen.getByRole('button', { name: 'next →' }));
    expect(onPrevious).toHaveBeenCalledTimes(1);
    expect(onNext).toHaveBeenCalledTimes(1);
  });

  it('writes the count quiet, where it is in the reading ink and a way to go celadon, no box', () => {
    render(<Pager mode="pages" label="tokens" {...page3} {...go} />);
    expect(inkOf(screen.getByText(fullText(/^41–60 of 727/)))).toBe(QUIET);
    expect(inkOf(screen.getByText('page 3 of 37'))).toBe(READING);
    for (const b of screen.getAllByRole('button')) {
      expect(b).toHaveClass('text-jade', 'text-small');
      expect(b.className).not.toMatch(/\bborder\b|\bbg-/);
    }
  });

  it('draws an end that cannot be taken in the quiet ink, and not as a control', () => {
    const { unmount } = render(
      <Pager
        mode="pages"
        label="tokens"
        {...page3}
        page={1}
        rows={{ from: 1, to: 20 }}
        onNext={() => {}}
      />
    );
    expect(screen.queryByRole('button', { name: '← prev' })).toBeNull();
    expect(inkOf(screen.getByText('← prev'))).toBe(QUIET);
    expect(screen.getByRole('button', { name: 'next →' })).toBeInTheDocument();
    unmount();
    render(
      <Pager
        mode="pages"
        label="tokens"
        {...page3}
        page={37}
        rows={{ from: 721, to: 727 }}
        onPrevious={() => {}}
      />
    );
    expect(screen.queryByRole('button', { name: 'next →' })).toBeNull();
    expect(inkOf(screen.getByText('next →'))).toBe(QUIET);
  });

  it('groups every figure and computes none: it writes the pages it is given', () => {
    render(
      <Pager
        mode="pages"
        label="blocks"
        page={100001}
        pageSize={20}
        rows={{ from: 2000001, to: 2000020 }}
        // the caller's figure, not ⌈53,025,887 / 20⌉ = 2,651,295: the pager divides nothing
        count={{ total: 53025887, pages: 2651300 }}
        {...go}
      />
    );
    expect(screen.getByText('page 100,001 of 2,651,300')).toBeInTheDocument();
    expect(text(screen.getByText(fullText(/^2,000,001–2,000,020 of 53,025,887/)))).toBe(
      '2,000,001–2,000,020 of 53,025,887 · 20 a page'
    );
  });

  it('keeps “· 20 a page” from 640 and leaves it below, the phone’s line', () => {
    render(<Pager mode="pages" label="tokens" {...page3} {...go} />);
    // re-pinned (lane C6's fix round): the rows a page and the dot that closes the range before
    // them, each from 640 and neither below: a phone's line never ends on a stray "·"
    const perPage = screen.getByText('20 a page');
    // re-pinned (lane C6's second fix round, T10): the dot, its space and the words are one part,
    // hidden below sm whole: no space and no empty box are left on a phone's line (the line never
    // wraps: a no-wrap unit, the dot held by a no-break space)
    const part = perPage.parentElement!;
    expect(part).toHaveClass('hidden', 'sm:inline');
    expect(part.textContent!.replace(/\u00a0/g, ' ')).toBe(' · 20 a page');
    expect(inFlowAt(part, 640)).toBe(true);
    expect(inFlowAt(part, 390)).toBe(false);
    const range = part.parentElement!;
    expect(range).toHaveClass('whitespace-nowrap');
    expect(range.querySelector('[data-fact]')).toBeNull();
    expect(
      [...range.childNodes]
        .filter((n) => n !== part)
        .map((n) => n.textContent)
        .join('')
    ).toBe('41–60 of 727');
  });

  it('gives a way to go a 28 px target from 640 and 32 below', () => {
    render(<Pager mode="pages" label="tokens" {...page3} {...go} />);
    for (const b of screen.getAllByRole('button'))
      expect([1280, 640, 390, 360].map((w) => targetHeightPx(b, w))).toEqual([28, 28, 32, 32]);
  });

  // Item 1a: an ordered list whose response counts no rows (the gallery's search): its rows and
  // its size, the page alone, the next by the response's own "more".
  it('pages an ordered list with no count: its rows, the page alone, the next by “more”', async () => {
    const user = userEvent.setup();
    const onNext = vi.fn();
    const { unmount } = render(
      <Pager
        mode="pages"
        label="objects"
        page={2}
        pageSize={24}
        rows={{ from: 25, to: 48 }}
        count={null}
        onPrevious={() => {}}
        onNext={onNext}
      />
    );
    expect(text(screen.getByRole('navigation', { name: 'objects' }))).toBe(
      '25–48 · 24 a page← prevpage 2next →'
    );
    await user.click(screen.getByRole('button', { name: 'next →' }));
    expect(onNext).toHaveBeenCalledTimes(1);
    unmount();
    render(
      <Pager
        mode="pages"
        label="objects"
        page={3}
        pageSize={24}
        rows={{ from: 49, to: 52 }}
        count={null}
        onPrevious={() => {}}
      />
    );
    expect(screen.queryByRole('button', { name: 'next →' })).toBeNull();
    expect(screen.getByText('page 3')).toBeInTheDocument();
  });

  // Item 1b: the list shrank under the reader: an empty page past the first is where it stands
  // and a way back, no rows and no count. Re-pinned (lane cd-fixes-controls, item 2): a page with
  // no rows is the list that moved under the reader (an empty page past the end, a page whose rows
  // run past the count, a page past the pages), and the pager says so once, in the quiet ink,
  // where the range stood: "the list changed as you paged".
  it('draws a page of a list that moved as where it stands, says so, and a way back', async () => {
    const user = userEvent.setup();
    const onPrevious = vi.fn();
    const { unmount } = render(
      <Pager
        mode="pages"
        label="holders"
        page={2}
        pageSize={20}
        rows={null}
        count={null}
        onPrevious={onPrevious}
      />
    );
    expect(text(screen.getByRole('navigation', { name: 'holders' }))).toBe(
      'the list changed as you paged← prevpage 2next →'
    );
    expect(inkOf(screen.getByText('the list changed as you paged'))).toBe(QUIET);
    expect(screen.queryByRole('button', { name: 'next →' })).toBeNull();
    await user.click(screen.getByRole('button', { name: '← prev' }));
    expect(onPrevious).toHaveBeenCalledTimes(1);
    unmount();
    // a page of 37 read at a tip where it holds rows past the count: a way on by the response
    const onNext = vi.fn();
    render(
      <Pager
        mode="pages"
        label="holders"
        page={37}
        pageSize={20}
        rows={null}
        count={null}
        onPrevious={() => {}}
        onNext={onNext}
      />
    );
    expect(text(screen.getByRole('navigation', { name: 'holders' }))).toBe(
      'the list changed as you paged← prevpage 37next →'
    );
    await user.click(screen.getByRole('button', { name: 'next →' }));
    expect(onNext).toHaveBeenCalledTimes(1);
  });

  it('refuses figures that do not hold together', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const at = (over: Record<string, unknown>) => () =>
      render(<Pager mode="pages" label="tokens" {...page3} {...over} {...go} />);
    expect(at({ page: 38 })).toThrow('Pager "tokens": page 38 of 37');
    expect(at({ rows: { from: 61, to: 60 } })).toThrow('Pager "tokens": rows 61–60');
    expect(at({ rows: { from: 41, to: 728 } })).toThrow('Pager "tokens": rows 41–728 of 727');
    expect(at({ rows: { from: 41, to: 61 } })).toThrow('Pager "tokens": 21 rows on a page of 20');
    expect(at({ page: 2.5 })).toThrow('Pager "tokens": page 2.5 is not a whole number');
    expect(at({ count: { total: 0, pages: 0 } })).toThrow('Pager "tokens": 0 pages');
    // an empty first page is no page to draw: a list with no rows draws no pager
    expect(at({ page: 1, rows: null })).toThrow('Pager "tokens": an empty first page');
  });
});

describe('Pager: a cursor in time', () => {
  it('says its order and goes newer or older; an end it cannot take is quiet', async () => {
    const user = userEvent.setup();
    const onOlder = vi.fn();
    render(
      <Pager
        mode="time"
        label="blocks"
        order="newest first"
        page={1}
        pages={2651295}
        onOlder={onOlder}
      />
    );
    const nav = screen.getByRole('navigation', { name: 'blocks' });
    expect(text(nav)).toBe('newest first← newerpage 1 of 2,651,295older →');
    expect(inkOf(screen.getByText('newest first'))).toBe(QUIET);
    expect(screen.queryByRole('button', { name: '← newer' })).toBeNull();
    expect(inkOf(screen.getByText('← newer'))).toBe(QUIET);
    await user.click(screen.getByRole('button', { name: 'older →' }));
    expect(onOlder).toHaveBeenCalledTimes(1);
  });

  it('writes the page alone where the caller knows no count of pages', () => {
    render(
      <Pager
        mode="time"
        label="feed"
        order="newest first"
        page={4}
        onNewer={() => {}}
        onOlder={() => {}}
      />
    );
    expect(screen.getByText('page 4')).toBeInTheDocument();
    expect(screen.getAllByRole('button').map((b) => b.textContent)).toEqual(['← newer', 'older →']);
  });

  // Re-pinned on purpose (lane cd-fixes-controls, the second read's NOTE 1): a list of one page
  // draws no pager by the helper (timePageAt gives null); a page with neither end to take is kept
  // data while the next page loads (page 1's, which has no way back, and no way on while the walk
  // is ahead), drawn where it stands, both ends quiet, so the pager does not leave and come back
  // under the reader (it drew nothing)
  it('draws a page whose two ends cannot be taken, both ends quiet', () => {
    render(<Pager mode="time" label="feed" order="newest first" page={1} pages={3} />);
    const nav = screen.getByRole('navigation', { name: 'feed' });
    expect(nav).toHaveTextContent(/^newest first← newerpage 1 of 3older →$/);
    expect(screen.queryAllByRole('button')).toEqual([]);
  });
});

describe('Pager: the short list’s own forms', () => {
  it('shows the rest of a short list, and the next of a long one, as ways to go', async () => {
    const user = userEvent.setup();
    const all = vi.fn();
    const next = vi.fn();
    render(
      <Pager
        mode="more"
        all={{ count: 8, singular: 'branch switch', plural: 'branch switches', onShow: all }}
        next={{ count: 50, onShow: next }}
      />
    );
    const buttons = screen.getAllByRole('button');
    expect(buttons.map(text)).toEqual(['all 8 branch switches ↓', 'next 50 ↓']);
    for (const b of buttons) expect(b).toHaveClass('text-jade');
    await user.click(buttons[0]);
    await user.click(buttons[1]);
    expect(all).toHaveBeenCalledTimes(1);
    expect(next).toHaveBeenCalledTimes(1);
  });

  it('groups its counts and agrees its noun', () => {
    render(<Pager mode="more" all={{ count: 1234, singular: 'holder', onShow: () => {} }} />);
    expect(text(screen.getByRole('button'))).toBe('all 1,234 holders ↓');
  });

  it('draws nothing with nothing more to show', () => {
    const { container } = render(<Pager mode="more" />);
    expect(container).toBeEmptyDOMElement();
  });
});

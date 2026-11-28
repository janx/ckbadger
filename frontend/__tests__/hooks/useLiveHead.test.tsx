import type { ReactNode } from 'react';
import { act, fireEvent, render, renderHook, screen, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import {
  useKnownTipHeight,
  useLiveHead,
  useStreamHead,
  type LiveHeadOptions,
} from '@/hooks/useLiveHead';

/** A row of a list newest first: a block's height and its hash. */
interface Row {
  hash: string;
  height: number;
  note?: string;
}
const row = (height: number, hash = `0x${height}`, note?: string): Row => ({ hash, height, note });
const rowKey = (r: Row) => r.hash;
const hashes = (rows: readonly Row[]) => rows.map(rowKey);

function scrollTo(y: number) {
  Object.defineProperty(window, 'scrollY', { value: y, writable: true, configurable: true });
  act(() => {
    window.dispatchEvent(new Event('scroll'));
  });
}

/** A query client of the page's own, the vitals in it as the status line would have read them. */
function clientWith() {
  const client = createTestQueryClient();
  function wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  }
  return { client, wrapper };
}

function renderLive(initial: Partial<LiveHeadOptions<Row>> & { rows: readonly Row[] | undefined }) {
  return renderHook((props: LiveHeadOptions<Row>) => useLiveHead(props), {
    initialProps: { rowKey, list: 'blocks', follow: true, ...initial },
    wrapper: clientWith().wrapper,
  });
}

describe('useLiveHead', () => {
  beforeEach(() => {
    Object.defineProperty(window, 'scrollY', { value: 0, writable: true, configurable: true });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('draws the first rows as they are, nothing highlighted, nothing waiting', () => {
    const first = [row(3), row(2), row(1)];
    const { result } = renderLive({ rows: first });
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    expect(result.current.fresh.size).toBe(0);
    expect(result.current.waiting).toBe(0);
  });

  it('lets new rows enter at the top, highlighted for two seconds, the last ones out', () => {
    vi.useFakeTimers();
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(5), row(4), row(3)] });
    expect(hashes(result.current.rows)).toEqual(['0x5', '0x4', '0x3']);
    expect([...result.current.fresh]).toEqual(['0x5', '0x4']);
    expect(result.current.waiting).toBe(0);
    act(() => {
      vi.advanceTimersByTime(1_999);
    });
    expect(result.current.fresh.size).toBe(2);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current.fresh.size).toBe(0);
  });

  it('down the page, holds the rows in view in their order and counts the new ones', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    // two blocks came: the page read again has them on top, and two of its rows left at its foot;
    // the block at 3 says something new about itself (its cycles, say)
    rerender({
      rowKey,
      list: 'blocks',
      follow: true,
      rows: [row(5), row(4), row(3, '0x3', 'cycles known')],
    });
    // the rows in view keep their keys and order: the page keeps its row count
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    // a held row the list still has is drawn as the list has it now: content, not a move
    expect(result.current.rows[0].note).toBe('cycles known');
    expect(result.current.waiting).toBe(2);
    expect(result.current.fresh.size).toBe(0);
    // more come while the reader is still down the page: still held, the count grows
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(6), row(5), row(4)] });
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    expect(result.current.waiting).toBe(3);
  });

  it('lets the waiting rows in, highlighted, when the reader asks (the line)', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(5), row(4), row(3)] });
    expect(result.current.waiting).toBe(2);
    act(() => result.current.show());
    expect(hashes(result.current.rows)).toEqual(['0x5', '0x4', '0x3']);
    expect([...result.current.fresh].sort()).toEqual(['0x4', '0x5']);
    expect(result.current.waiting).toBe(0);
  });

  it('lets the waiting rows in with the next ones when the reader is back at the top', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(4), row(3), row(2)] });
    expect(result.current.waiting).toBe(1);
    // scrolling up alone lets nothing in (the line stays until it is used or rows come)
    scrollTo(0);
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(5), row(4), row(3)] });
    expect(hashes(result.current.rows)).toEqual(['0x5', '0x4', '0x3']);
    expect([...result.current.fresh].sort()).toEqual(['0x4', '0x5']);
    expect(result.current.waiting).toBe(0);
  });

  it('replaces a row a reorg removed, at the top with the next read', () => {
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    // block 3 was reorged out: the read has another block at its height
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(3, '0x3b'), row(2), row(1)] });
    expect(hashes(result.current.rows)).toEqual(['0x3b', '0x2', '0x1']);
    expect([...result.current.fresh]).toEqual(['0x3b']);
    // and a row that is only gone leaves, with nothing highlighted
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(2), row(1)] });
    expect(hashes(result.current.rows)).toEqual(['0x2', '0x1']);
  });

  it('down the page, keeps a reorged row in view until the reader lets the rows in', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(3, '0x3b'), row(2), row(1)] });
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    expect(result.current.waiting).toBe(1);
    act(() => result.current.show());
    expect(hashes(result.current.rows)).toEqual(['0x3b', '0x2', '0x1']);
  });

  it('draws a stream older page under the held rows, and counts none of it', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(9), row(8)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(10), row(9), row(8)] });
    expect(result.current.waiting).toBe(1);
    // the reader, down the stream, reads its next page
    rerender({
      rowKey,
      list: 'blocks',
      follow: true,
      rows: [row(10), row(9), row(8), row(7), row(6)],
    });
    expect(hashes(result.current.rows)).toEqual(['0x9', '0x8', '0x7', '0x6']);
    expect(result.current.waiting).toBe(1);
  });

  // READ-A A7a: when none of the held rows is on the list any more (the reader stayed down longer
  // than a page of rows takes to come, or came back from a hidden tab), the list's rows are a floor
  // of what came, not the count: "3+ new", never "3 new".
  it('says the count is a floor when none of the held rows is on the list any more', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(5), row(4), row(3)] });
    expect(result.current.waiting).toBe(2);
    expect(result.current.more).toBe(false);
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(9), row(8), row(7)] });
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    expect(result.current.waiting).toBe(3);
    expect(result.current.more).toBe(true);
  });

  // polish lane H2's fix round (READ-H H5): a row drawn as it was drawn, because the list has it no
  // more, is named, so the page can say of it only what stays true
  it('names the drawn rows the list has no more: held rows the list moved past', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2), row(1)] });
    expect(result.current.stale.size).toBe(0);
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(5), row(4), row(3)] });
    // 3 is still on the list (read again); 2 and 1 are drawn as they were
    expect(hashes(result.current.rows)).toEqual(['0x3', '0x2', '0x1']);
    expect([...result.current.stale]).toEqual(['0x2', '0x1']);
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(9), row(8), row(7)] });
    expect([...result.current.stale]).toEqual(['0x3', '0x2', '0x1']);
    // let in: the drawn rows are the list's again
    act(() => result.current.show());
    expect(result.current.stale.size).toBe(0);
  });

  it('moves nothing on a list that does not follow its head (a later page)', () => {
    const { result, rerender } = renderLive({ rows: [row(3), row(2)], follow: false });
    rerender({ rowKey, list: 'blocks', follow: false, rows: [row(5), row(4)] });
    expect(hashes(result.current.rows)).toEqual(['0x5', '0x4']);
    expect(result.current.fresh.size).toBe(0);
    expect(result.current.waiting).toBe(0);
    // the first page again: its rows are drawn as read, none of them new
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(9), row(8)] });
    expect(hashes(result.current.rows)).toEqual(['0x9', '0x8']);
    expect(result.current.fresh.size).toBe(0);
  });

  it('starts another list anew: nothing held, nothing highlighted', () => {
    scrollTo(500);
    const { result, rerender } = renderLive({ rows: [row(3), row(2)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(4), row(3)] });
    expect(result.current.waiting).toBe(1);
    rerender({ rowKey, list: 'dao', follow: true, rows: [row(7), row(6)] });
    expect(hashes(result.current.rows)).toEqual(['0x7', '0x6']);
    expect(result.current.waiting).toBe(0);
  });

  it('clears the highlight clock when it unmounts', () => {
    const setTimeoutSpy = vi.spyOn(window, 'setTimeout');
    const clearTimeoutSpy = vi.spyOn(window, 'clearTimeout');
    const { rerender, unmount } = renderLive({ rows: [row(1)] });
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(2), row(1)] });
    const at = setTimeoutSpy.mock.calls.findIndex(([, delay]) => delay === 2_000);
    expect(at).toBeGreaterThanOrEqual(0);
    const handle = setTimeoutSpy.mock.results[at]?.value;
    unmount();
    expect(clearTimeoutSpy).toHaveBeenCalledWith(handle);
    setTimeoutSpy.mockRestore();
    clearTimeoutSpy.mockRestore();
  });
});

// READ-A A3: pressing the line lets the rows in and unmounts it; focus must not fall to <body>. It
// stands at the list's top, right before the first row, which says once what entered.
describe('useLiveHead · focus after the line', () => {
  function List({ rows, follow = true }: { rows: readonly Row[]; follow?: boolean }) {
    const live = useLiveHead({ rows, rowKey, list: 'blocks', follow });
    return (
      <div>
        <div ref={live.topRef} />
        {live.waiting > 0 && (
          <button type="button" onClick={live.show}>
            {live.waiting} new
          </button>
        )}
        <div
          ref={live.rowsTop.ref}
          tabIndex={-1}
          data-testid="rows-top"
          onBlur={live.rowsTop.onBlur}
        >
          {live.rowsTop.said && `${live.rowsTop.said.count} entered`}
        </div>
        {live.rows.map((r) => (
          <a key={r.hash} href={`#${r.hash}`}>
            {r.hash}
          </a>
        ))}
      </div>
    );
  }

  it('puts focus at the list’s top when the line lets the rows in, and says once what entered', () => {
    scrollTo(500);
    const { rerender } = render(<List rows={[row(2), row(1)]} />, {
      wrapper: clientWith().wrapper,
    });
    rerender(<List rows={[row(4), row(3), row(2)]} />);
    const line = screen.getByRole('button', { name: '2 new' });
    line.focus();
    fireEvent.click(line);
    expect(screen.queryByRole('button')).toBeNull();
    const top = screen.getByTestId('rows-top');
    expect(document.activeElement).toBe(top);
    expect(top).toHaveTextContent('2 entered');
    // said once: when focus leaves the list's top, it says nothing more
    act(() => top.blur());
    expect(top).toHaveTextContent('');
  });
});

// The one clock (polish M2): a page that is its own head is read again when the chain's tip moves,
// the tip the page already knows (the vitals the status line reads, `['network-stats']`): the
// hook reads no tip of its own.
describe('useLiveHead · a page read again when the tip moves', () => {
  const tipAt = (height: number, hash = `0x${height}`) => ({
    latestBlock: height,
    latestBlockHash: hash,
  });
  function renderPage() {
    const { client, wrapper } = clientWith();
    const readOnTip = vi.fn();
    const hook = renderHook((props: LiveHeadOptions<Row>) => useLiveHead(props), {
      initialProps: { rowKey, list: 'blocks', follow: true, rows: [row(3)], readOnTip },
      wrapper,
    });
    // the query client tells its observers on its own clock (a timeout), so the vitals are
    // written and that clock let run before anything is asked of the page
    const vitals = async (height: number, hash?: string) => {
      await act(async () => {
        client.setQueryData(['network-stats'], tipAt(height, hash));
        await new Promise((resolve) => setTimeout(resolve, 10));
      });
    };
    return { ...hook, client, readOnTip, vitals };
  }

  it('reads the list again each time the tip moves, never for the tip it was first read under', async () => {
    const { client, readOnTip, vitals } = renderPage();
    // the hook asks nothing itself: the vitals are the status line's to read
    expect(client.getQueryState(['network-stats'])?.fetchStatus ?? 'idle').toBe('idle');
    await vitals(3);
    expect(readOnTip).not.toHaveBeenCalled();
    await vitals(4);
    expect(readOnTip).toHaveBeenCalledTimes(1);
    // the vitals read again with the tip where it was: nothing to read
    await vitals(4);
    expect(readOnTip).toHaveBeenCalledTimes(1);
    await vitals(5);
    expect(readOnTip).toHaveBeenCalledTimes(2);
  });

  it('reads it again when a reorg replaces the tip at its height', async () => {
    const { readOnTip, vitals } = renderPage();
    await vitals(4, '0x4a');
    await vitals(4, '0x4b');
    expect(readOnTip).toHaveBeenCalledTimes(1);
  });

  it('reads nothing while the list does not follow, and once when it follows again after the tip moved', async () => {
    const { readOnTip, vitals, rerender } = renderPage();
    await vitals(3);
    rerender({ rowKey, list: 'blocks', follow: false, rows: [row(1)], readOnTip });
    await vitals(4);
    await vitals(5);
    expect(readOnTip).not.toHaveBeenCalled();
    rerender({ rowKey, list: 'blocks', follow: true, rows: [row(3)], readOnTip });
    expect(readOnTip).toHaveBeenCalledTimes(1);
  });
});

describe('useStreamHead', () => {
  function wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={createTestQueryClient()}>{children}</QueryClientProvider>;
  }
  /** Where a row stands: its hash at its height (the explorer's is the hash at block:index). */
  const at = (r: Row) => `${r.hash}@${r.height}`;

  it('puts the rows its head read brings above the stream, asking with every row it holds', async () => {
    const read = vi.fn(async (known: ReadonlySet<string>) => {
      // re-pinned on purpose (READ-A A8): what the stream holds is said by place, not by key
      expect([...known].sort()).toEqual(['0x1@1', '0x2@2']);
      // re-pinned on purpose (follow-up A): the read answers down to the first row the stream
      // holds, that row included (it answered the new rows alone, and a read that meets no row it
      // holds now went to the stream's end)
      return [row(4), row(3), row(2)];
    });
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(2), row(1)],
          rowKey,
          rowAt: at,
          list: 'all',
          queryKey: ['stream-head', 'all'],
          read,
          enabled: true,
          every: 60_000,
        }),
      { wrapper }
    );
    await waitFor(() => expect(hashes(result.current.rows)).toEqual(['0x4', '0x3', '0x2', '0x1']));
    expect(result.current.error).toBeNull();
  });

  // Polish M2 follow-up A: the stream's head read replaces what it covers, as a page's read does.
  // It answers down to the first row the stream already holds; a row above that one which it no
  // longer has was removed by a reorg, and leaves.
  it('drops a row a reorg removed from above the first row its read knew', async () => {
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(3), row(2), row(1)],
          rowKey,
          rowAt: at,
          list: 'all',
          queryKey: ['stream-head', 'reorg'],
          // 3 was reorged out; another transaction stands at its height; 2 is the first it knew
          read: async () => [row(4), row(3, '0x3b'), row(2)],
          enabled: true,
          every: 60_000,
        }),
      { wrapper }
    );
    await waitFor(() => expect(hashes(result.current.rows)).toEqual(['0x4', '0x3b', '0x2', '0x1']));
  });

  it('drops every row it held when its read reached the stream’s end knowing none of them', async () => {
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(2), row(1)],
          rowKey,
          rowAt: at,
          list: 'all',
          queryKey: ['stream-head', 'all-gone'],
          read: async () => [row(5, '0x5b')],
          enabled: true,
          every: 60_000,
        }),
      { wrapper }
    );
    await waitFor(() => expect(hashes(result.current.rows)).toEqual(['0x5b']));
  });

  // READ-A A8: a reorged block's transactions are mostly mined again, in another block. A row the
  // stream holds is the same row only at the same place (the same transaction, in the same block,
  // at the same index: the stream's cursor), so the read goes down to the first row that still
  // stands where it stood; what it covered and no longer has leaves, and a transaction mined again
  // stands at its new place.
  it('reads past a transaction mined again elsewhere, down to a row still in its place', async () => {
    const read = vi.fn(async (known: ReadonlySet<string>) => {
      expect([...known].sort()).toEqual(['0x0@99', '0x1@100', '0x2@101']);
      // blocks 100 and 101 were reorged: 0x2 was mined again in 102, 0x1 was dropped; the read
      // goes past 0x2 (not at its place) down to 0x0, still at 99
      return [row(102, '0x5'), row(102, '0x2'), row(99, '0x0')];
    });
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(101, '0x2'), row(100, '0x1'), row(99, '0x0')],
          rowKey,
          rowAt: at,
          list: 'all',
          queryKey: ['stream-head', 'two-block-reorg'],
          read,
          enabled: true,
          every: 60_000,
        }),
      { wrapper }
    );
    await waitFor(() => expect(hashes(result.current.rows)).toEqual(['0x5', '0x2', '0x0']));
    // the transaction mined again stands at its new block
    expect(result.current.rows[1].height).toBe(102);
  });

  it('leaves the rows as they were when its read fails, and says the error', async () => {
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(2), row(1)],
          rowKey,
          rowAt: at,
          list: 'all',
          queryKey: ['stream-head', 'failing'],
          read: async () => {
            throw new Error('head read failed');
          },
          enabled: true,
          every: 60_000,
        }),
      { wrapper }
    );
    await waitFor(() => expect(result.current.error?.message).toBe('head read failed'));
    expect(hashes(result.current.rows)).toEqual(['0x2', '0x1']);
  });
});

// Lane Q, second fix round (READ-Q2 Q2-6 b): the known tip's height, from the same observed vitals.
describe('useKnownTipHeight', () => {
  it('is the vitals’ latest block, observed, null until they answered', async () => {
    const client = createTestQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useKnownTipHeight(), { wrapper });
    expect(result.current).toBeNull();
    act(() => {
      client.setQueryData(['network-stats'], {
        latestBlock: 21_120_342,
        latestBlockHash: `0x${'42'.repeat(32)}`,
      });
    });
    await waitFor(() => expect(result.current).toBe(21_120_342));
  });
});

import type { ReactNode } from 'react';
import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTestQueryClient } from '@/__tests__/utils/test-utils';
import { useLiveHead, useStreamHead, type LiveHeadOptions } from '@/hooks/useLiveHead';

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

  it('puts the rows its head read brings above the stream, asking with every row it holds', async () => {
    const read = vi.fn(async (known: ReadonlySet<string>) => {
      expect([...known].sort()).toEqual(['0x1', '0x2']);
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

  it('leaves the rows as they were when its read fails, and says the error', async () => {
    const { result } = renderHook(
      () =>
        useStreamHead({
          rows: [row(2), row(1)],
          rowKey,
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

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

function renderLive(initial: Partial<LiveHeadOptions<Row>> & { rows: readonly Row[] | undefined }) {
  return renderHook((props: LiveHeadOptions<Row>) => useLiveHead(props), {
    initialProps: { rowKey, list: 'blocks', follow: true, ...initial },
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

describe('useStreamHead', () => {
  function wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={createTestQueryClient()}>{children}</QueryClientProvider>;
  }

  it('puts the rows its head read brings above the stream, asking with every row it holds', async () => {
    const read = vi.fn(async (known: ReadonlySet<string>) => {
      expect([...known].sort()).toEqual(['0x1', '0x2']);
      return [row(4), row(3)];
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

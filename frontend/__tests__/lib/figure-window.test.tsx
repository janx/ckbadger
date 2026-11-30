import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { ChartFigure } from '@/components/home/mini-chart';
import { Vital } from '@/components/stats-bar';
import {
  LAST_RECENT_BLOCKS,
  NOW,
  RECENT_BLOCKS,
  THIS_EPOCH,
  dayWindow,
  hourWindow,
  blocksWindow,
  countWindowWords,
  windowWords,
} from '@/lib/figure-window';

/**
 * A figure states its window (polish 2026-11-26, 2.1): the words of each kind, the two figures
 * that must state one, and the one number the header strip's window is read from.
 */
describe('windowWords: a window in words, one way', () => {
  it('says now, this epoch, the day by its date, the hour, and the last blocks by their count', () => {
    expect(windowWords(NOW)).toBe('now');
    expect(windowWords(THIS_EPOCH)).toBe('in this epoch');
    expect(windowWords(dayWindow('11/26'))).toBe('11/26');
    expect(windowWords(hourWindow('17:00'))).toBe('17:00');
    expect(windowWords(blocksWindow(1_000))).toBe('over the last 1,000 blocks');
    expect(windowWords(LAST_RECENT_BLOCKS)).toBe('over the last 600 blocks');
  });

  it('refuses a day or an hour with no words, and a window of fewer than two blocks', () => {
    expect(() => dayWindow('')).toThrow('a day is named by its label');
    expect(() => hourWindow('')).toThrow('an hour is named by its label');
    expect(() => blocksWindow(1)).toThrow('1 is no window of blocks');
    expect(() => blocksWindow(2.5)).toThrow('2.5 is no window of blocks');
  });
});

describe('the header strip reads its window from what the API computes', () => {
  // `/statistics/network` reads `avgBlockTime` and `hashRate` over NETWORK_STATS_BLOCK_TIME_WINDOW
  // gaps up to the tip: the strip says so with the same number, never a guess
  it('names the same number of blocks as crates/api/src/routes/statistics.rs', () => {
    const rust = readFileSync(
      join(__dirname, '..', '..', '..', 'crates', 'api', 'src', 'routes', 'statistics.rs'),
      'utf8'
    );
    const window = /const NETWORK_STATS_BLOCK_TIME_WINDOW: usize = (\d+);/.exec(rust);
    expect(window, 'the API names its window').not.toBeNull();
    expect(Number(window![1])).toBe(RECENT_BLOCKS);
    // the block time and the hash rate are both read over those headers
    expect(rust).toMatch(
      /list_blocks_desc\(Some\(latest_block\), NETWORK_STATS_BLOCK_TIME_WINDOW \+ 1\)/
    );
    expect(rust).toMatch(/estimate_hash_rate_from_window\(&window_headers\)/);
  });
});

describe('a figure does not type-check without its window', () => {
  it('requires the window of a ChartFigure and of a Vital', () => {
    const figure = (
      // @ts-expect-error a home tile states its window (null only while its series loads)
      <ChartFigure title="Block time" subtitle="daily average" body={{ state: 'loading' }} />
    );
    const vital = (
      // @ts-expect-error a header vital states its window
      <Vital label="Hash rate" layout="mining" value="64.33 PH/s" form="line" />
    );
    expect(figure.props).not.toHaveProperty('window');
    expect(vital.props).not.toHaveProperty('window');
  });
});

// Lane A6 (its second fix round wrote these words in lib/activity-runs.ts as a second
// `windowWords`; the fourth, READ-A6 A5, moved them here, one module for a window's words, under a
// name of their own): the window a COUNT is taken over (the home feed's routine row), not a
// figure's. A window of some length is said in the site's one duration form, cut ("in 56m 7s"); a
// window of no length (one block, or blocks of one time) in blocks, the one exact unit there is
// ("in 1 block"): its rows fell in one block's interval, not in no time (the duration form's "0ms"
// was a false precision). The figure's words are untouched.
describe('countWindowWords: the window a count is taken over, in words', () => {
  it('says a window of some length in the duration form, and one of no length in blocks', () => {
    expect(countWindowWords({ ms: 3_367_400, blocks: 9 })).toBe('in 56m 7s');
    expect(countWindowWords({ ms: 8000, blocks: 2 })).toBe('in 8s');
    expect(countWindowWords({ ms: 0, blocks: 1 })).toBe('in 1 block');
    expect(countWindowWords({ ms: 0, blocks: 2 })).toBe('in 2 blocks');
  });

  it('refuses a window of no length in no block, or of some length in one block', () => {
    expect(() => countWindowWords({ ms: 0, blocks: 0 })).toThrow(
      'a window of 0 ms in 0 blocks is no window'
    );
    expect(() => countWindowWords({ ms: 5, blocks: 1 })).toThrow(
      'a window of 5 ms in 1 block is no window'
    );
  });

  it('is not the figure’s window: a figure’s blocks are the last ones up to the tip', () => {
    expect(countWindowWords({ ms: 0, blocks: 600 })).toBe('in 600 blocks');
    expect(windowWords(blocksWindow(600))).toBe('over the last 600 blocks');
  });
});

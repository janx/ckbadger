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

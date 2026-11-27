import { describe, expect, it } from 'vitest';
import type { FiberChannel } from '@/lib/api';
import { FIBER_STATE_WORDS, fiberDuration } from '@/lib/fiber-format';

describe('fiber-format', () => {
  it('reads an exact ms string on the site’s one duration form, never "0 d 0 h 3 m" (FF-F5, FF-C6)', () => {
    expect(fiberDuration('201578', 'lifetime')).toBe('3m 21s');
    expect(fiberDuration('14820000', 'lifetime')).toBe('4h 7m');
    expect(fiberDuration('703140000', 'lifetime')).toBe('8d 3h');
    expect(() => fiberDuration('-5', 'lifetime')).toThrow('Fiber lifetime: invalid duration -5');
    expect(() => fiberDuration('9007199254740993', 'lifetime')).toThrow();
  });

  it('names the four states with the board’s words', () => {
    expect(FIBER_STATE_WORDS).toEqual({
      open: 'open',
      cooperativelyClosed: 'closed together',
      forceClosed: 'force-closed · not settled',
      settled: 'force-closed · settled',
    });
  });
});

describe('epochDelayWords', () => {
  // Re-sync round B, rule 5 (H3; re-pinned from "says a since delay in words: relative epochs with
  // any fraction, or an absolute epoch"): the API sends a decoded epoch delay only for a valid
  // RELATIVE epoch `since`, with no `relative` flag (an absolute epoch is a `delaySince`, worded by
  // `sinceDelayWords`), so the "until epoch 180" case cannot be sent and leaves.
  it('says a relative epoch delay in words, with any fraction', async () => {
    const { epochDelayWords } = await import('@/lib/fiber-format');
    expect(epochDelayWords({ epochs: 6, index: 0, length: 1 })).toBe('6 epochs');
    expect(epochDelayWords({ epochs: 1, index: 0, length: 1 })).toBe('1 epoch');
    // polish lane L's fix round (READ-L L10): a delay is a length of time, the mixed number as it
    // was ("6 + 1 / 2 epochs" read as arithmetic); the header's form is for a position in an epoch
    expect(epochDelayWords({ epochs: 6, index: 1, length: 2 })).toBe('6 1/2 epochs');
    expect(() => epochDelayWords({ epochs: 1, index: 2, length: 2 })).toThrow(
      'invalid epoch delay'
    );
  });

  it('reads every decoded epoch delay as relative', async () => {
    const { epochDelayWords } = await import('@/lib/fiber-format');
    expect(epochDelayWords({ epochs: 180, index: 0, length: 1 })).toBe('180 epochs');
  });
});

describe('stageEpoch', () => {
  it('reads an evidence stage epoch on the site’s one epoch form (R2b-b-16)', async () => {
    const { stageEpoch } = await import('@/lib/fiber-format');
    expect(stageEpoch('11639+836/1434', 17_268_391)).toBe('11,639 · 836 / 1,434');
    expect(() => stageEpoch('11639 836/1434', 17_268_391)).toThrow('Fiber stage epoch');
    expect(() => stageEpoch('1+5/5', 1805)).toThrow();
  });

  // The stage's block is the header the epoch comes from: the zero epoch is genesis's alone.
  it('judges the stage epoch by the header rule against the stage’s block', async () => {
    const { stageEpoch } = await import('@/lib/fiber-format');
    expect(() => stageEpoch('0+0/0', 17_268_391)).toThrow(
      'block 17268391: epoch 0(0/0) is the genesis header’s alone'
    );
  });
});

// Re-sync round B, rule 5 (old lane C5, plan rvom D3): a commitment's delay is any u64 the chain carries; the page reads it by shape.
describe('sinceDelayWords', () => {
  it('says a delay that is not a relative epoch as the since it is, exactly', async () => {
    const { sinceDelayWords } = await import('@/lib/fiber-format');
    const since = (
      relative: boolean,
      metric: 'blockNumber' | 'epoch' | 'timestamp' | null,
      value: string | null,
      valid = true
    ) => sinceDelayWords({ raw: '1', relative, metric, value, valid });
    expect(since(false, 'blockNumber', '42')).toBe('absolute · block #42');
    expect(since(true, 'blockNumber', '100')).toBe('relative · 100 blocks');
    expect(since(true, 'blockNumber', '1')).toBe('relative · 1 block');
    expect(since(true, 'timestamp', '3600')).toBe('relative · 3,600 seconds');
    expect(since(true, 'timestamp', '1')).toBe('relative · 1 second');
    expect(since(false, 'timestamp', '1700000000')).toBe('absolute · unix time 1,700,000,000');
    expect(since(false, 'epoch', '180+3/10')).toBe('absolute · epoch 180 + 3/10');
    // past 2^53, exact
    expect(since(true, 'blockNumber', '72057594037927935')).toBe(
      'relative · 72,057,594,037,927,935 blocks'
    );
    // a value CKB's since rules reject, whatever its bits name
    expect(since(true, 'epoch', '6+0/1', false)).toBe('not a valid since');
    expect(since(true, null, null, false)).toBe('not a valid since');
  });

  it('refuses a description the API never sends', async () => {
    const { sinceDelayWords } = await import('@/lib/fiber-format');
    expect(() =>
      sinceDelayWords({ raw: '7', relative: true, metric: null, value: null, valid: true })
    ).toThrow('Fiber delay 7');
    expect(() =>
      sinceDelayWords({ raw: '7', relative: false, metric: 'epoch', value: '1.5', valid: true })
    ).toThrow('Fiber delay 7');
  });
});

describe('commitmentDelay', () => {
  it('reads the delay by its shape: a relative epoch, any other since, or none in the args (P2WSH)', async () => {
    const { commitmentDelay } = await import('@/lib/fiber-format');
    const { default: epoch } = await import('@/__tests__/fixtures/fiber-force-closed.json');
    const { default: block } = await import('@/__tests__/fixtures/fiber-delay-block-detail.json');
    const { default: p2wsh } = await import('@/__tests__/fixtures/fiber-p2wsh-detail.json');
    expect(commitmentDelay(epoch as FiberChannel, 'c')).toEqual({
      kind: 'relativeEpoch',
      words: '1 epoch',
    });
    expect(commitmentDelay(block as FiberChannel, 'c')).toEqual({
      kind: 'since',
      valid: true,
      words: 'absolute · block #42',
    });
    expect(commitmentDelay(p2wsh as FiberChannel, 'c')).toEqual({ kind: 'witnessScript' });
  });

  it('refuses fields that contradict each other', async () => {
    const { commitmentDelay } = await import('@/lib/fiber-format');
    const { default: epoch } = await import('@/__tests__/fixtures/fiber-force-closed.json');
    const { default: block } = await import('@/__tests__/fixtures/fiber-delay-block-detail.json');
    const fields = (over: Partial<FiberChannel>) => ({ ...(epoch as FiberChannel), ...over });
    // both shapes, or neither, for one delay
    expect(() =>
      commitmentDelay(fields({ delaySince: (block as FiberChannel).delaySince }), 'chan')
    ).toThrow('chan: delay 11529216145580097537 has both');
    expect(() => commitmentDelay(fields({ delayEpochDecoded: null }), 'chan')).toThrow(
      'chan: delay 11529216145580097537 has neither'
    );
    // a decoded delay without the delay
    expect(() => commitmentDelay(fields({ delayEpoch: null }), 'chan')).toThrow(
      'chan: a decoded delay without delayEpoch'
    );
    // a description of another value
    expect(() => commitmentDelay({ ...(block as FiberChannel), delayEpoch: '43' }, 'chan')).toThrow(
      'chan: delaySince describes 42, not 43'
    );
  });
});

describe('commitmentWait', () => {
  it('gives a relative epoch delay’s wait, and for any other delay why none is computed', async () => {
    const { commitmentWait } = await import('@/lib/fiber-format');
    expect(commitmentWait({ kind: 'relativeEpoch', words: '6 epochs' })).toEqual({
      words: '6 epochs',
      reason: null,
    });
    expect(commitmentWait({ kind: 'since', valid: true, words: 'absolute · block #42' })).toEqual({
      words: null,
      reason: {
        sentence: '(absolute · block #42) is not a relative epoch',
        short: 'is not a relative epoch',
      },
    });
    expect(commitmentWait({ kind: 'since', valid: false, words: 'not a valid since' })).toEqual({
      words: null,
      reason: { sentence: 'is not a valid since value', short: 'is not a valid since' },
    });
    expect(commitmentWait({ kind: 'witnessScript' })).toEqual({
      words: null,
      reason: {
        sentence:
          'is in the witness script, which the chain shows only when the commitment cell is spent',
        short: 'is in the witness script',
      },
    });
  });
});

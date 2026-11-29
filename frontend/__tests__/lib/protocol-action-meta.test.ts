import { describe, expect, it } from 'vitest';
import { protocolActionMeta } from '@/lib/protocol-action-meta';
import type { ActivityProtocolAction } from '@/lib/api';

const pa = (metadata: ActivityProtocolAction['metadata']): ActivityProtocolAction => ({
  protocol: 'dao',
  protocolName: 'Nervos DAO',
  action: 'withdraw_complete',
  metadata,
});

describe('protocolActionMeta', () => {
  it('reads every integer from its exact decimal string, past 2^53 too', () => {
    const meta = protocolActionMeta(
      pa({
        capacity: '9007199254740993',
        compensation: '12345678901234567',
        depositBlock: '19695550',
      })
    );
    expect(meta.capacity).toBe(BigInt('9007199254740993'));
    expect(meta.compensation).toBe(BigInt('12345678901234567'));
    expect(meta.depositBlock).toBe(BigInt(19695550));
  });

  it('reads the string facts as they are and absent keys as null', () => {
    const meta = protocolActionMeta({
      protocol: 'fiber',
      protocolName: 'Fiber',
      action: 'channel_close',
      // the indexer's form (`0x` + the 36-byte out point key); it was an invented `0xabc:0`
      metadata: { channelOutpoint: `0x${'ab'.repeat(32)}00000000` },
    });
    expect(meta).toEqual({
      capacity: null,
      compensation: null,
      depositBlock: null,
      channelOutpoint: `0x${'ab'.repeat(32)}00000000`,
      btcTxid: null,
      btcOutputIndex: null,
      owner: null,
    });
  });

  it('fails fast on a JSON number: free-form JSON carries integers as exact strings', () => {
    expect(() =>
      protocolActionMeta(
        pa({ capacity: 2605000000000 } as unknown as ActivityProtocolAction['metadata'])
      )
    ).toThrow(
      'dao:withdraw_complete metadata.capacity is the JSON number 2605000000000, not an exact integer string'
    );
  });

  it('fails fast on a string that is not an integer', () => {
    expect(() => protocolActionMeta(pa({ capacity: '26.5' }))).toThrow(
      'dao:withdraw_complete metadata.capacity "26.5" is not an integer'
    );
  });
});

describe('protocolActionMeta — the facts each DAO step must carry', () => {
  it('requires the capacity of a deposit', () => {
    expect(() =>
      protocolActionMeta({
        protocol: 'dao',
        protocolName: 'Nervos DAO',
        action: 'deposit',
        metadata: {},
      })
    ).toThrow('dao:deposit metadata.capacity is missing');
  });

  it('requires the capacity and deposit block of a withdraw request', () => {
    expect(() =>
      protocolActionMeta({
        protocol: 'dao',
        protocolName: 'Nervos DAO',
        action: 'withdraw_request',
        metadata: { capacity: '1' },
      })
    ).toThrow('dao:withdraw_request metadata.depositBlock is missing');
  });

  it('requires the capacity and compensation of a completed withdraw', () => {
    expect(() =>
      protocolActionMeta({
        protocol: 'dao',
        protocolName: 'Nervos DAO',
        action: 'withdraw_complete',
        metadata: { capacity: '1' },
      })
    ).toThrow('dao:withdraw_complete metadata.compensation is missing');
  });

  it('asks nothing of a protocol whose metadata is optional', () => {
    expect(
      protocolActionMeta({
        protocol: 'utxoswap',
        protocolName: 'UTXOSwap',
        action: 'swap',
        metadata: {},
      }).capacity
    ).toBeNull();
  });
});

it('reads an exact Bitcoin output index without numeric coercion', () => {
  expect(
    protocolActionMeta({
      protocol: 'rgbpp',
      protocolName: 'RGB++',
      action: 'transfer',
      metadata: { btcTxid: '0xabc', outIndex: '4294967295' },
    }).btcOutputIndex
  ).toBe(BigInt('4294967295'));
});

// lane exactness, part B6: a DAO action's owner, the lock hash of the cell that took the step (metadata.lockHash, the
// indexer's, sent without 0x), read once and normalised; a malformed one is refused
describe('protocolActionMeta — the owner of a DAO step', () => {
  it('reads the owner as a 0x lock hash, sent with or without the prefix', () => {
    const hash = 'AB'.repeat(32);
    expect(protocolActionMeta(pa({ capacity: '1', compensation: '1', lockHash: hash })).owner).toBe(
      `0x${'ab'.repeat(32)}`
    );
    expect(
      protocolActionMeta(pa({ capacity: '1', compensation: '1', lockHash: `0x${hash}` })).owner
    ).toBe(`0x${'ab'.repeat(32)}`);
    expect(protocolActionMeta(pa({ capacity: '1', compensation: '1' })).owner).toBeNull();
  });
  it('refuses a lock hash that is not 32 bytes of hex', () => {
    expect(() =>
      protocolActionMeta(pa({ capacity: '1', compensation: '1', lockHash: '24' }))
    ).toThrow('dao:withdraw_complete metadata.lockHash "24" is not a lock hash');
  });
});

// Polish lane W, part A: a Nervos DAO withdrawal of a wholly occupied deposit earns 0 (mainnet's
// 0xec4dbbb9…923e60: `compensation: "0"`), a fact read as it is; an amount below zero is no
// amount the indexer writes for a DAO step, refused with the step named.
describe('protocolActionMeta — a DAO amount is never below zero', () => {
  it('reads a compensation of 0 as the fact it is', () => {
    expect(
      protocolActionMeta(
        pa({
          capacity: '10200000000',
          compensation: '0',
          lockHash: 'c697aade9c6d7f44b23579d14e0a5b1700b3724e2f1a0739a8fcbb1623f689d2',
        })
      ).compensation
    ).toBe(BigInt(0));
  });

  it('refuses a negative compensation or capacity of a DAO step', () => {
    expect(() => protocolActionMeta(pa({ capacity: '10200000000', compensation: '-1' }))).toThrow(
      'dao:withdraw_complete metadata.compensation -1 is below zero'
    );
    expect(() => protocolActionMeta(pa({ capacity: '-10200000000', compensation: '0' }))).toThrow(
      'dao:withdraw_complete metadata.capacity -10200000000 is below zero'
    );
  });
});

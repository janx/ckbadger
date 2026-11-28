// Polish lane S, fix round (READ-S S7): an m-NFT token's name had four writers and two spellings:
// "#1400" in its class's list and feed, "#1,400" in its own page's h1, "null #7" on a cell's line
// for a class with no name. One function writes it, the h1's spelling.
import { describe, expect, it } from 'vitest';
import { mnftTokenName } from '@/lib/mnft-name';

describe('mnftTokenName', () => {
  it('is its class’s name and its index, grouped as the site writes a number after #', () => {
    expect(mnftTokenName('Non-Fungible Santa Claus', 276)).toBe('Non-Fungible Santa Claus #276');
    expect(mnftTokenName('Non-Fungible Santa Claus', 1400)).toBe('Non-Fungible Santa Claus #1,400');
    expect(mnftTokenName('Santa', 5_996_749)).toBe('Santa #5,996,749');
  });

  it('is its index alone where the class has no name', () => {
    expect(mnftTokenName(null, 7)).toBe('#7');
    expect(mnftTokenName(null, 1400)).toBe('#1,400');
  });

  it('refuses an index that is not a token’s (a u32)', () => {
    expect(() => mnftTokenName('X', -1)).toThrow('m-NFT token index -1');
    expect(() => mnftTokenName('X', 2 ** 32)).toThrow('m-NFT token index 4294967296');
    expect(() => mnftTokenName('X', 1.5)).toThrow('m-NFT token index 1.5');
  });
});

import { createHash } from 'node:crypto';
import { sha256 } from '@/lib/sha256';

const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
const text = (s: string) => new TextEncoder().encode(s);

describe('sha256 (FIPS 180-4), the hash a Bitcoin transaction id is made of', () => {
  it('gives the standard digests of the empty message, "abc" and the two-block message', () => {
    expect(hex(sha256(new Uint8Array(0)))).toBe(
      'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
    );
    expect(hex(sha256(text('abc')))).toBe(
      'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
    );
    expect(hex(sha256(text('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq')))).toBe(
      '248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1'
    );
  });

  it('agrees with Node’s SHA-256 at every length around the block edges and on a large input', () => {
    for (let n = 0; n <= 130; n++) {
      const data = Uint8Array.from({ length: n }, (_, i) => (i * 37 + n) & 0xff);
      expect(hex(sha256(data))).toBe(createHash('sha256').update(data).digest('hex'));
    }
    const big = Uint8Array.from({ length: 200_003 }, (_, i) => (i * 131) & 0xff);
    expect(hex(sha256(big))).toBe(createHash('sha256').update(big).digest('hex'));
  });
});

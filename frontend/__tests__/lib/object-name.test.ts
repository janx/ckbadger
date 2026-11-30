import { objectNumber, sporeObjectName, sporeObjectNumber } from '@/lib/object-name';
import { mnftTokenName, mnftTokenNumber } from '@/lib/mnft-name';

const NBSP = '\u00a0';

// Polish lane D6, D6-1 (board 12, ask 1, ruled (a)): a Spore whose content states an `id` beside
// its DNA is named "collection name #number", the `id` its number, written as the site writes an
// object's number after a "#" (grouped), by the one writer an m-NFT token's name goes through too.
describe('an object’s number and name, one writer', () => {
  it('writes an object’s number grouped after a "#", the m-NFT token’s and the Spore’s alike', () => {
    expect(objectNumber(BigInt(2730))).toBe('#2,730');
    expect(objectNumber(BigInt(0))).toBe('#0');
    // the two standards' numbers cannot disagree: one writer under both
    for (const n of [0, 7, 276, 1400, 2730, 4_294_967_295])
      expect(sporeObjectNumber(String(n), 'spore 0x01')).toBe(mnftTokenNumber(n));
    // re-pinned on purpose (lane D6's fix round, READ-D6 D5): the number held to the name's last
    // word by a no-break space
    expect(mnftTokenName('Non-Fungible Santa Claus', 276)).toBe(
      `Non-Fungible Santa Claus${NBSP}#276`
    );
  });

  // Lane D6's fix round (READ-D6 D5): a "#2,730" alone at a line's start reads as a count of its
  // own, so the writer holds the number to the last word of the name before it (a no-break space;
  // the name itself still breaks between its words). Plain text (the agent's Markdown view, read by
  // programs that split on spaces) takes an ordinary space: there is no line to break.
  it('holds the number to the name’s last word on a page, an ordinary space in plain text', () => {
    expect(sporeObjectName('Cellula BitCell', '3065', 'x')).toBe(`Cellula BitCell${NBSP}#3,065`);
    expect(sporeObjectName(null, '2730', 'x')).toBe(`Object${NBSP}#2,730`);
    expect(mnftTokenName(null, 1400)).toBe(`m-NFT${NBSP}#1,400`);
    expect(sporeObjectName('Cellula BitCell', '3065', 'x', 'text')).toBe('Cellula BitCell #3,065');
    expect(mnftTokenName('Class A', 9, 'text')).toBe('Class A #9');
    // no number: nothing to hold
    expect(sporeObjectName('Nervape', null, 'x')).toBe('Nervape');
  });

  // every number the API can send (`item_dna_number`): a JSON integer of 64 bits, an exact decimal
  it('writes every integer the API can send, exactly: zero, a negative, either 64-bit bound', () => {
    expect(sporeObjectNumber('2730', 'x')).toBe('#2,730');
    expect(sporeObjectNumber('0', 'x')).toBe('#0');
    expect(sporeObjectNumber('-5', 'x')).toBe('#-5');
    expect(sporeObjectNumber('-1234', 'x')).toBe('#-1,234');
    expect(sporeObjectNumber('18446744073709551615', 'x')).toBe('#18,446,744,073,709,551,615');
    expect(sporeObjectNumber('-9223372036854775808', 'x')).toBe('#-9,223,372,036,854,775,808');
  });

  // anything else is no number the API sends: a broken answer, refused with where it was read
  it('refuses what the API never sends as a number, naming the object', () => {
    for (const bad of [
      '',
      ' 12',
      '0012',
      '-0',
      '+5',
      '2.5',
      '1e3',
      'A1',
      '18446744073709551616',
      '-9223372036854775809',
    ])
      expect(() => sporeObjectNumber(bad, 'spore 0xabc')).toThrow(/^spore 0xabc: /);
  });

  // the agent Markdown view runs the writer in the embedded QuickJS runtime, whose
  // `toLocaleString` groups nothing: measured on the lane's own build, "# Nervape #2730" where the
  // page writes "Nervape #2,730". The writer groups its digits itself, whatever the locale does.
  it('groups the digits itself, the same with no locale grouping in the runtime', () => {
    const bigint = vi.spyOn(BigInt.prototype, 'toLocaleString').mockImplementation(function (
      this: bigint
    ) {
      return this.toString();
    });
    const number = vi.spyOn(Number.prototype, 'toLocaleString').mockImplementation(function (
      this: number
    ) {
      return String(this);
    });
    try {
      expect(sporeObjectName('Nervape', '2730', 'x')).toBe(`Nervape${NBSP}#2,730`);
      expect(sporeObjectNumber('-1234567', 'x')).toBe('#-1,234,567');
      expect(mnftTokenName('Class A', 1400)).toBe(`Class A${NBSP}#1,400`);
      expect(mnftTokenNumber(4_294_967_295)).toBe('#4,294,967,295');
    } finally {
      bigint.mockRestore();
      number.mockRestore();
    }
  });

  it('names a Spore by its collection and number; with no number, as its page did', () => {
    expect(sporeObjectName('Nervape', '2730', 'x')).toBe(`Nervape${NBSP}#2,730`);
    expect(sporeObjectName('Cellula BitCell', '3066', 'x')).toBe(`Cellula BitCell${NBSP}#3,066`);
    // no number stated: the collection's name, as before
    expect(sporeObjectName('拯救民主', null, 'x')).toBe('拯救民主');
    // no collection named: "Object" and its number (it was "Object #2730"), else "Spore object"
    expect(sporeObjectName(null, '2730', 'x')).toBe(`Object${NBSP}#2,730`);
    expect(sporeObjectName(null, null, 'x')).toBe('Spore object');
  });
});

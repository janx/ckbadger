import { bytes, envelope, transaction } from '@/__tests__/utils/bitcoin-tx';
import { fetchTransactionHex, MAX_TX_HEX, readInscription } from '@/lib/btcfs-inscription';
import { PICTURE_LAYERS, pictureBudget, readLayers } from '@/lib/object-picture';

// Fix round (READ-M M7): a click always ends. What a click asks of another host is bounded and
// each bound is named in the failure it causes: the bytes read (a Bitcoin transaction is at most
// 4,000,000 bytes, 8,000,000 hex characters: a block's weight), the layers asked for (16), asked
// one at a time; and the hex is checked by a loop (the regular expression overflowed the stack at
// 4 MB).
const PNG = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Array(16).fill(4));
afterEach(() => vi.restoreAllMocks());

describe('the bounds of what a click reads', () => {
  it('reads no answer longer than a Bitcoin transaction can be', async () => {
    const tx = transaction([envelope('image/png', PNG)]);
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response('ab'.repeat(4_000_001), { status: 200 })
    );
    await expect(
      fetchTransactionHex(tx.txid, 'mainnet', new AbortController().signal, {
        left: MAX_TX_HEX * 2,
        total: MAX_TX_HEX * 2,
      })
    ).rejects.toThrow(
      'the answer is longer than a Bitcoin transaction can be (8,000,000 hex characters)'
    );
  });

  it('checks 4 MB of hex without overflowing the stack', () => {
    const big = `${'ab'.repeat(4_000_000)}`;
    expect(() => readInscription(big, { txid: '00'.repeat(32), index: 0 })).toThrow(
      /^(?!.*call stack).*$/
    );
    expect(() => readInscription('abc', { txid: '00'.repeat(32), index: 0 })).toThrow(
      'not a whole Bitcoin transaction (no hex)'
    );
  });

  it('asks for no picture of more layers than it reads, and names the bound', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    const tx = transaction([envelope('image/png', PNG)]);
    const layers = Array.from({ length: PICTURE_LAYERS + 1 }, () => ({ txid: tx.txid, index: 0 }));
    await expect(
      readLayers(
        { kind: 'layered', undrawnParts: 0, markup: '<svg/>', layers },
        'mainnet',
        new Map(),
        pictureBudget(),
        new AbortController().signal,
        () => {}
      )
    ).rejects.toThrow(`the picture names 17 layers; this page reads at most ${PICTURE_LAYERS}`);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  // re-pinned on purpose (second fix round, READ-M2 M2-5): layers of one transaction are one
  // request now, so the layers here are of two transactions
  it('asks for the layers one at a time', async () => {
    const tx = transaction([envelope('image/png', PNG), envelope('image/png', PNG)]);
    const second = transaction([envelope('image/png', PNG)], { prevout: 0x44 });
    let open = 0;
    let most = 0;
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
      open += 1;
      most = Math.max(most, open);
      await new Promise((done) => setTimeout(done, 5));
      open -= 1;
      return new Response(String(url).includes(second.txid) ? second.raw : tx.raw, {
        status: 200,
      });
    });
    const markup = `<svg xmlns="http://www.w3.org/2000/svg"><image href="btcfs://${tx.txid}i0"/><image href="btcfs://${second.txid}i0"/></svg>`;
    await readLayers(
      {
        kind: 'layered',
        undrawnParts: 0,
        markup,
        layers: [
          { txid: tx.txid, index: 0 },
          { txid: second.txid, index: 0 },
        ],
      },
      'mainnet',
      new Map(),
      pictureBudget(),
      new AbortController().signal,
      () => {}
    );
    expect(most).toBe(1);
  });
});

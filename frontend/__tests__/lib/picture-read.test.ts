import { bytes, envelope, transaction } from '@/__tests__/utils/bitcoin-tx';
import {
  PICTURE_HEX,
  composePicture,
  layerKey,
  pictureSrc,
  pictureBudget,
  readLayers,
  REQUEST_LIMIT_MS,
  RequestTimeout,
  type ReadFiles,
} from '@/lib/object-picture';

// Second fix round (READ-M2 M2-5): a click that ends and can succeed. Each transaction is read
// once (a picture's layers grouped by transaction), each request has its own time limit, the
// files already read are kept for the next click, and one click reads a bounded number of bytes.
const PNG = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Array(16).fill(4));
const JPEG = bytes([0xff, 0xd8, 0xff, 0xe0], new Array(16).fill(3));
const two = transaction([envelope('image/png', PNG), envelope('image/jpeg', JPEG)]);
const other = { txid: 'cd'.repeat(32), raw: '' };
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});
const layered = (layers: { txid: string; index: number }[]) => ({
  kind: 'layered' as const,
  undrawnParts: 0,
  markup: `<svg xmlns="http://www.w3.org/2000/svg">${layers
    .map((l) => `<image href="btcfs://${l.txid}i${l.index}"/>`)
    .join('')}</svg>`,
  layers,
});

describe('what a click reads', () => {
  it('reads each transaction once, however many of its inscriptions the picture names', async () => {
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(two.raw, { status: 200 }));
    const files: ReadFiles = new Map();
    const picture = layered([
      { txid: two.txid, index: 0 },
      { txid: two.txid, index: 1 },
    ]);
    const seen: number[] = [];
    await readLayers(
      picture,
      'mainnet',
      files,
      pictureBudget(),
      new AbortController().signal,
      (n) => seen.push(n)
    );
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(seen).toEqual([2]);
    const svg = new TextDecoder().decode(composePicture(picture, files).bytes);
    expect(svg).toContain('data:image/png;base64,');
    expect(svg).toContain('data:image/jpeg;base64,');
  });

  it('gives each request its own time limit, and keeps what it read for the next click', async () => {
    vi.useFakeTimers();
    let answers = 0;
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(
      (url, init) =>
        new Promise((done, fail) => {
          if (String(url).includes(two.txid)) {
            answers += 1;
            done(new Response(two.raw, { status: 200 }));
          } else
            init?.signal?.addEventListener('abort', () => fail(new DOMException('', 'AbortError')));
        })
    );
    const files: ReadFiles = new Map();
    const picture = layered([
      { txid: two.txid, index: 0 },
      { txid: other.txid, index: 0 },
    ]);
    const first = readLayers(
      picture,
      'mainnet',
      files,
      pictureBudget(),
      new AbortController().signal,
      () => {}
    );
    const settled = first.catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    expect(await settled).toBeInstanceOf(RequestTimeout);
    expect([...files.keys()]).toEqual([layerKey({ txid: two.txid, index: 0 })]);
    // the next click asks only for what is missing
    fetchSpy.mockClear();
    const again = readLayers(
      picture,
      'mainnet',
      files,
      pictureBudget(),
      new AbortController().signal,
      () => {}
    );
    const settledAgain = again.catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(REQUEST_LIMIT_MS);
    await settledAgain;
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(String(fetchSpy.mock.calls[0][0])).toContain(other.txid);
    expect(answers).toBe(1);
  });

  it('reads no more than a bounded number of hex characters in one click, and names the bound', async () => {
    // three transactions of about 2.9 MB each: each a transaction a block can hold, together more
    // than one click reads
    const body = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Uint8Array(2_900_000));
    const big = [0x41, 0x42, 0x43].map((prevout) =>
      transaction([envelope('image/png', body)], { prevout })
    );
    expect(big.every((t) => t.raw.length < 8_000_000)).toBe(true);
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
      const t = big.find((b) => String(url).includes(b.txid))!;
      return new Response(t.raw, { status: 200 });
    });
    const files: ReadFiles = new Map();
    await expect(
      readLayers(
        layered(big.map((t) => ({ txid: t.txid, index: 0 }))),
        'mainnet',
        files,
        pictureBudget(),
        new AbortController().signal,
        () => {}
      )
    ).rejects.toThrow(
      // re-pinned on purpose (third fix round, READ-M3 M3-6 a): the bound is the plate's for its
      // life, so its words name the picture's answers, not a click's
      `the picture’s answers are longer than this page reads for one picture (${PICTURE_HEX.toLocaleString('en-US')} hex characters)`
    );
    expect(fetchSpy).toHaveBeenCalledTimes(3);
    expect(files.size).toBe(2);
    // building three transactions of 2.9 MB takes seconds, more under a loaded machine
  }, 60_000);
});

// Second fix round (READ-M2 M2-9): a blob: URL of this site is made only for a raster image of a
// closed list; any other type is refused by name (an `image/x+xml` blob is an XML document of this
// origin, in which a script runs).
describe('the address a file is drawn from', () => {
  beforeEach(() => {
    Object.defineProperty(URL, 'createObjectURL', { configurable: true, value: () => 'blob:t/1' });
  });
  it('makes a blob only of png, jpeg, gif, webp, avif or bmp; an SVG a data: address', () => {
    const b = new Uint8Array([1, 2, 3]);
    for (const t of [
      'image/png',
      'image/jpeg',
      'image/gif',
      'image/webp',
      'image/avif',
      'image/bmp',
    ])
      expect(pictureSrc({ mediaType: t, bytes: b }), t).toEqual({
        src: 'blob:t/1',
        objectUrl: true,
      });
    expect(pictureSrc({ mediaType: 'image/svg+xml', bytes: b }).src).toMatch(
      /^data:image\/svg\+xml;base64,/
    );
    expect(() => pictureSrc({ mediaType: 'image/x+xml', bytes: b })).toThrow(
      'this page draws no image/x+xml file'
    );
    expect(() => pictureSrc({ mediaType: 'image/vnd.microsoft.icon', bytes: b })).toThrow(
      'this page draws no image/vnd.microsoft.icon file'
    );
  });
});

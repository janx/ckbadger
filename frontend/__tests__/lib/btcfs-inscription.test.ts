import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { bytes, envelope, hex, transaction } from '@/__tests__/utils/bitcoin-tx';
import {
  INSCRIPTION_HOST,
  fetchTransactionHex,
  MAX_TX_HEX,
  imageType,
  inscriptionTxUrl,
  readInscription,
} from '@/lib/btcfs-inscription';

const PNG = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], new Array(300).fill(1));
const JPEG = bytes([0xff, 0xd8, 0xff, 0xe0], new Array(40).fill(2));

describe('reading a DOB inscription out of its Bitcoin transaction', () => {
  it('takes the n-th envelope’s file, its pushes joined, its declared image type kept', () => {
    const tx = transaction([envelope('image/png', PNG, 100), envelope('image/jpeg', JPEG)]);
    const first = readInscription(tx.raw, { txid: tx.txid, index: 0 });
    expect(first.mediaType).toBe('image/png');
    expect(hex(first.bytes)).toBe(hex(PNG));
    const second = readInscription(tx.raw, { txid: tx.txid, index: 1 });
    expect(second.mediaType).toBe('image/jpeg');
    expect(hex(second.bytes)).toBe(hex(JPEG));
  });

  it('reads the image type from the bytes where the envelope declares none of its own', () => {
    // the mainnet inscription 02017289…b69i0 declares application/octet-stream over a JPEG
    const tx = transaction([envelope('application/octet-stream', JPEG)]);
    expect(readInscription(tx.raw, { txid: tx.txid, index: 0 }).mediaType).toBe('image/jpeg');
  });

  it('refuses a transaction whose bytes are not the id asked for', () => {
    const tx = transaction([envelope('image/png', PNG)]);
    const other = 'ab'.repeat(32);
    expect(() => readInscription(tx.raw, { txid: other, index: 0 })).toThrow(
      `the transaction sent is ${tx.txid}, not ${other}`
    );
  });

  it('refuses an index past the envelopes the transaction holds, and a file that is no image', () => {
    const tx = transaction([envelope('image/png', PNG)]);
    expect(() => readInscription(tx.raw, { txid: tx.txid, index: 1 })).toThrow(
      'it holds no inscription i1 (1 DOB envelope)'
    );
    const text = transaction([envelope('text/plain', bytes('hello'))]);
    // re-pinned on purpose (third fix round, READ-M3 M3-1): the refusal names the rule
    expect(() => readInscription(text.raw, { txid: text.txid, index: 0 })).toThrow(
      'inscription i0: its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml'
    );
  });

  it('refuses bytes that are not one whole transaction', () => {
    const tx = transaction([envelope('image/png', PNG)]);
    expect(() => readInscription(tx.raw.slice(0, -10), { txid: tx.txid, index: 0 })).toThrow(
      /not a whole Bitcoin transaction/
    );
    expect(() => readInscription(`${tx.raw}00`, { txid: tx.txid, index: 0 })).toThrow(
      /not a whole Bitcoin transaction/
    );
  });

  // re-pinned on purpose (third fix round, READ-M3 M3-1): one rule for each kind, no chain: a
  // raster file by its bytes' signature whatever is declared, an SVG only by the exact declared type
  // (its bytes were sniffed too), anything else refused by name (a declared image type was taken)
  it('names a raster file by its bytes, an SVG by its exact declared type, nothing else', () => {
    expect(imageType('application/octet-stream', PNG)).toBe('image/png');
    expect(imageType('image/jpg', JPEG)).toBe('image/jpeg');
    expect(imageType('', bytes('GIF89a', [0, 0]))).toBe('image/gif');
    expect(imageType('', bytes('RIFF', [0, 0, 0, 0], 'WEBPVP8 '))).toBe('image/webp');
    expect(imageType('', bytes([0, 0, 0, 0x20], 'ftypavif', [0, 0]))).toBe('image/avif');
    expect(imageType('', bytes('BM', [0, 0, 0, 0]))).toBe('image/bmp');
    expect(imageType('image/svg+xml', bytes('<svg/>'))).toBe('image/svg+xml');
    const svgText = bytes('<svg xmlns="http://www.w3.org/2000/svg"/>');
    for (const [declared, body] of [
      ['text/plain', svgText],
      ['image/avif', bytes([1, 2, 3])],
      ['application/json', bytes('{"a":1}')],
      ['image/x-icon', bytes([0, 0, 1, 0])],
    ] as const)
      expect(() => imageType(declared, body), declared).toThrow(
        'its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml'
      );
  });
});

describe('fetching it, on the reader’s click only', () => {
  afterEach(() => vi.restoreAllMocks());

  it('asks mempool.space for the raw transaction, with no referrer, no credentials, no cache', async () => {
    const tx = transaction([envelope('image/png', PNG)]);
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(tx.raw, { status: 200 }));
    const controller = new AbortController();
    // the transaction is read once and its inscriptions out of it (second fix round, READ-M2 M2-5:
    // the one-inscription fetch is gone)
    const budget = { left: MAX_TX_HEX, total: MAX_TX_HEX };
    const raw = await fetchTransactionHex(tx.txid, 'mainnet', controller.signal, budget);
    expect(readInscription(raw, { txid: tx.txid, index: 0 }).mediaType).toBe('image/png');
    expect(budget.left).toBe(MAX_TX_HEX - raw.length);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0];
    expect(url).toBe(`https://mempool.space/api/tx/${tx.txid}/hex`);
    expect(init).toMatchObject({
      referrerPolicy: 'no-referrer',
      credentials: 'omit',
      cache: 'no-store',
      signal: controller.signal,
    });
    expect(INSCRIPTION_HOST).toBe('mempool.space');
  });

  it('says what the host answered when it is no transaction', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('nope', { status: 404 }));
    await expect(
      fetchTransactionHex('ab'.repeat(32), 'mainnet', new AbortController().signal, {
        left: MAX_TX_HEX,
        total: MAX_TX_HEX,
      })
    ).rejects.toThrow('mempool.space answered 404');
  });

  it('names a host for mainnet inscriptions only (a testnet inscription’s network is not established)', () => {
    expect(inscriptionTxUrl('ab'.repeat(32), 'mainnet')).toBe(
      `https://mempool.space/api/tx/${'ab'.repeat(32)}/hex`
    );
    expect(inscriptionTxUrl('ab'.repeat(32), 'testnet')).toBeNull();
  });
});

// Polish lane M, fix round (READ-M M1): a txid is the hash of the transaction WITHOUT its witness,
// and the inscription's bytes are IN the witness. Comparing the ids refuses an answer that is
// plainly another transaction; it covers no byte of the picture. What the page reads is the file
// as the host sent it, and nothing may say it was checked against Bitcoin.
describe('what the id comparison is, and is not', () => {
  it('covers no byte of the picture: two transactions that differ only in it share one id', () => {
    const real = transaction([envelope('image/png', PNG)]);
    const forged = transaction([envelope('image/jpeg', JPEG)]);
    expect(forged.txid).toBe(real.txid);
    // the forged bytes are read under the real id, as sent: the comparison does not stop them
    expect(readInscription(forged.raw, { txid: real.txid, index: 0 }).mediaType).toBe('image/jpeg');
  });

  it('is said nowhere as a check of the picture', () => {
    const root = join(__dirname, '..', '..', '..');
    for (const file of [
      'docs/OBJECT_SYSTEM.md',
      'frontend/public/llms.txt',
      'frontend/public/llms-full.txt',
      'frontend/lib/btcfs-inscription.ts',
      'frontend/components/asset/off-chain-picture.tsx',
    ]) {
      const text = readFileSync(join(root, file), 'utf8');
      expect(text, file).not.toMatch(/checked (by|against) (its|the) (transaction )?id/i);
      expect(text, file).not.toMatch(/what Bitcoin holds/i);
    }
  });

  // Second fix round (READ-M2 M2-6): three comments still said the transaction was "checked" or
  // "the one asked for", which only its id is (a forged witness hashes to the same id). In the files
  // that speak of the Bitcoin picture, no "checked" and no "the one asked for" stands within 200
  // characters of "inscription" or "transaction". Integration follow-up (the lead's run on
  // polish/int7): it walked all of lib/ and met a not-found page's lookup, "checked", beside the
  // entity kind "transaction", which says nothing of an inscription; the files it reads are now the
  // picture path's, derived: the four of it and every file under lib/ that imports one of them.
  it('is said nowhere on the picture path as checked, or as the one asked for', () => {
    const lib = join(__dirname, '..', '..', 'lib');
    const walk = (dir: string): string[] =>
      readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
        e.isDirectory()
          ? walk(join(dir, e.name))
          : e.name.endsWith('.ts')
            ? [join(dir, e.name)]
            : []
      );
    const files = new Map(
      walk(lib).map((file) => [file.slice(lib.length + 1), readFileSync(file, 'utf8')] as const)
    );
    const path = picturePath(files);
    // the path is derived, not empty: its four and the one importer there is today
    expect(path).toEqual(expect.arrayContaining([...PICTURE_PATH, 'dob-genes.ts']));
    expect(saidChecked(files, path)).toEqual([]);
  });

  it('reads the picture path’s files and no others', () => {
    const files = new Map([
      ['btcfs.ts', 'export const x = 1;'],
      ['elsewhere.ts', '// the transaction was checked: a lookup of a not-found page\n'],
      ['reader.ts', "import { x } from '@/lib/btcfs';\n// the transaction was checked\n"],
      ['sub/near.ts', "import { readInscription } from '@/lib/btcfs-inscription';\n"],
    ]);
    const path = picturePath(files);
    expect(path.sort()).toEqual(['btcfs.ts', 'reader.ts', 'sub/near.ts']);
    expect(saidChecked(files, path)).toEqual(['reader.ts: checked']);
  });
});

/** The files that read or write the Bitcoin picture, by name under lib/. */
const PICTURE_PATH = ['btcfs-inscription.ts', 'btcfs.ts', 'object-picture.ts', 'sha256.ts'];

/** The picture path: its four files, and every file under lib/ that imports one of them. */
function picturePath(files: ReadonlyMap<string, string>): string[] {
  const names = PICTURE_PATH.map((f) => f.replace(/\.ts$/, '')).join('|');
  const imports = new RegExp(`from '(?:@/lib/|\\./)(?:${names})'`);
  return [...files]
    .filter(([file, text]) => PICTURE_PATH.includes(file) || imports.test(text))
    .map(([file]) => file);
}

/** Each "checked" or "the one asked for" within 200 characters of an inscription or a transaction. */
function saidChecked(files: ReadonlyMap<string, string>, path: readonly string[]): string[] {
  const found: string[] = [];
  for (const file of path) {
    // a comment's words, its line breaks and leading stars read as one space
    const text = files.get(file)!.replace(/\s*\n\s*(\*|\/\/)?\s*/g, ' ');
    for (const m of text.matchAll(/\bchecked\b|the one asked for/gi)) {
      const near = text.slice(Math.max(0, m.index - 200), m.index + m[0].length + 200);
      if (/inscription|transaction/i.test(near)) found.push(`${file}: ${m[0]}`);
    }
  }
  return found;
}

// Fix round (READ-M M9): the n-th envelope is counted where inscriptions are counted: per input, in
// the script that ran (the item before the control block, an annex dropped), never in a signature
// or another stack item; and an envelope with an operation that is no push is no envelope, and
// does not fail the others.
describe('where envelopes are counted', () => {
  it('counts only the script that ran, not an envelope planted in another stack item', () => {
    const planted = envelope('image/jpeg', JPEG);
    const tx = transaction([envelope('image/png', PNG)], { stack: [planted] });
    expect(readInscription(tx.raw, { txid: tx.txid, index: 0 }).mediaType).toBe('image/png');
    expect(() => readInscription(tx.raw, { txid: tx.txid, index: 1 })).toThrow(
      'it holds no inscription i1 (1 DOB envelope)'
    );
  });
  it('drops an annex and finds the script before the control block', () => {
    const tx = transaction([envelope('image/png', PNG)], { annex: true });
    expect(readInscription(tx.raw, { txid: tx.txid, index: 0 }).mediaType).toBe('image/png');
  });
  it('takes an envelope holding a non-push operation for no envelope, and reads the next', () => {
    const broken = [0x00, 0x63, 3, ...bytes('DOB'), 0xac, 0x68];
    const tx = transaction([broken, envelope('image/png', PNG)]);
    expect(readInscription(tx.raw, { txid: tx.txid, index: 0 }).mediaType).toBe('image/png');
  });
});

// Fix round (READ-M M6): untrusted bytes never become a document of this site: "image/png'
// onload='alert(1)" was taken whole and written into a DOB/1 SVG. Re-pinned on purpose by the third
// fix round (READ-M3 M3-1): a declared type names only an SVG, exactly; markup in it names nothing.
describe('a declared type', () => {
  const PNG = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], [1, 2, 3]);
  it('names nothing but an SVG, exactly, and never carries markup', () => {
    expect(imageType("image/png' onload='alert(1)", PNG)).toBe('image/png');
    expect(imageType('image/png$&', PNG)).toBe('image/png');
    expect(() => imageType('image/svg+xml" onload="x', bytes('{"a":1}'))).toThrow(
      'its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml'
    );
    expect(imageType('IMAGE/SVG+XML; charset=utf-8', bytes('<svg/>'))).toBe('image/svg+xml');
    expect(() => imageType('image/vnd.microsoft.icon', bytes([0, 0, 1, 0]))).toThrow(
      'its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml'
    );
  });
});

// Second fix round (READ-M2 M2-8): a transaction of two inputs counts the envelopes across its
// inputs in input order; and three scripts this reader counts otherwise than ord does
// (ord/src/inscriptions/envelope.rs, as READ-M2 read it), pinned as documented differences: which
// reader the DOB/1 renderers follow is not established here (no reference DOB reader is in this
// repository; the hand-back says so), so neither count is called right.
describe('envelopes across inputs, and where this reader differs from ord', () => {
  const PNG8 = bytes([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], [1, 2, 3]);
  const JPEG4 = bytes([0xff, 0xd8, 0xff, 0xe0], [3, 3]);
  const read = (raw: string, txid: string, index: number) =>
    readInscription(raw, { txid, index }).mediaType;
  it('counts the envelopes of two inputs in input order', () => {
    const GIF8 = bytes('GIF89a', [1, 2]);
    const tx = transaction([envelope('image/png', PNG8), envelope('image/gif', GIF8)], {
      more: [[envelope('image/jpeg', JPEG4)]],
    });
    expect(read(tx.raw, tx.txid, 0)).toBe('image/png');
    expect(read(tx.raw, tx.txid, 1)).toBe('image/gif');
    expect(read(tx.raw, tx.txid, 2)).toBe('image/jpeg');
  });
  it('takes an envelope holding OP_1NEGATE for none (ord: a push of 0x81, an envelope)', () => {
    const negate = [
      0x00,
      0x63,
      3,
      ...bytes('DOB'),
      1,
      1,
      9,
      ...bytes('image/png'),
      0x00,
      0x4f,
      0x68,
    ];
    const tx = transaction([negate, envelope('image/png', PNG8)]);
    expect(read(tx.raw, tx.txid, 0)).toBe('image/png');
    expect(() => read(tx.raw, tx.txid, 1)).toThrow('it holds no inscription i1 (1 DOB envelope)');
  });
  it('takes an envelope whose last field has no value for none (ord: an envelope, its field incomplete)', () => {
    const incomplete = [0x00, 0x63, 3, ...bytes('DOB'), 1, 1, 9, ...bytes('image/png'), 1, 5, 0x68];
    const tx = transaction([incomplete, envelope('image/jpeg', JPEG4)]);
    expect(read(tx.raw, tx.txid, 0)).toBe('image/jpeg');
  });
  it('reads a second start inside a first as the envelope (ord: neither, the scan resumes after)', () => {
    const inner = envelope('image/png', PNG8);
    const cut = [0x00, 0x63, 3, ...bytes('DOB'), ...inner];
    const tx = transaction([cut]);
    expect(read(tx.raw, tx.txid, 0)).toBe('image/png');
  });
});

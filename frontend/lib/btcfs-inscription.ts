/**
 * The file a `btcfs://<txid>i<n>` names, read out of its Bitcoin transaction (ruling 5 of the
 * polish plan, 2026-11-26: the page fetches nothing off-chain on its own; the reader clicks once
 * and the image loads in the page; the choice is not remembered).
 *
 * A DOB inscription is the n-th envelope tagged "DOB" in the transaction's witness (`lib/btcfs.ts`):
 * `OP_0 OP_IF "DOB" 1 <content type> OP_0 <body pushes…> OP_ENDIF`, the ordinals layout under its
 * own tag, so no ordinals indexer serves it. The page reads it from the transaction itself: one
 * GET of the raw transaction from mempool.space (the explorer the page already links for the
 * inscription), with no referrer, no credentials and no cache.
 *
 * What this page does not establish (polish lane M, fix round, READ-M M1): the answer is hashed
 * and its id compared with the txid CKB names, and a Bitcoin txid is the double SHA-256 of the transaction WITHOUT its witness,
 * while the inscription's bytes are IN the witness. So the comparison only refuses an answer that
 * is plainly another transaction; it covers no byte of the picture. The picture is as
 * mempool.space sends it; CKB names the Bitcoin transaction, and this page cannot check the
 * picture against Bitcoin (that would take the BIP-341 commitment of the script and its control
 * block to the spent output's key, read from that output's own transaction). The page says so.
 * Nothing is kept: the caller holds the bytes for as long as it draws them.
 */
import type { BtcfsInscription } from '@/lib/btcfs';
import { sha256 } from '@/lib/sha256';

/** The one host an inscription is read from. */
export const INSCRIPTION_HOST = 'mempool.space';

/**
 * A refusal another click cannot change (third fix round, READ-M3 M3-6 d): the host's whole answer
 * read and refused, or a bound of this page met; the plate offers no click after it.
 */
export class Refused extends Error {}

/**
 * The raw transaction's address at the host, for mainnet inscriptions; which Bitcoin network a
 * testnet DOB's inscription names is not established (`bitcoinTxHref`), so other networks have
 * none and their pictures are not loaded.
 */
export function inscriptionTxUrl(txid: string, network: string): string | null {
  if (!/^[0-9a-f]{64}$/.test(txid)) throw new Error(`Invalid Bitcoin txid ${JSON.stringify(txid)}`);
  return network === 'mainnet' ? `https://${INSCRIPTION_HOST}/api/tx/${txid}/hex` : null;
}

export interface InscriptionFile {
  /**
   * An image type a browser draws: a raster file's by its bytes' signature, an SVG's by its exact
   * declared type (`imageType`).
   */
  mediaType: string;
  bytes: Uint8Array<ArrayBuffer>;
}

const hexOf = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
const startsWith = (b: Uint8Array, prefix: readonly number[], at = 0) =>
  prefix.every((x, i) => b[at + i] === x);
const ascii = (s: string) => Array.from(s, (c) => c.charCodeAt(0));

/**
 * The type of a file this page draws (third fix round, READ-M3 M3-1; one rule for each kind, no
 * chain): a raster file by its BYTES' signature (png, jpeg, gif, webp, avif, bmp), whatever the
 * envelope declares (a JPEG declared `image/jpg` is a JPEG); an SVG only by the exact declared type
 * `image/svg+xml` (its bytes are text, no signature); anything else is refused by name. The bytes
 * are read at fixed offsets only, nothing scans them.
 */
export function imageType(declared: string, bytes: Uint8Array): string {
  if (startsWith(bytes, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return 'image/png';
  if (startsWith(bytes, [0xff, 0xd8, 0xff])) return 'image/jpeg';
  if (startsWith(bytes, ascii('GIF87a')) || startsWith(bytes, ascii('GIF89a'))) return 'image/gif';
  if (startsWith(bytes, ascii('RIFF')) && startsWith(bytes, ascii('WEBP'), 8)) return 'image/webp';
  if (
    startsWith(bytes, ascii('ftyp'), 4) &&
    (startsWith(bytes, ascii('avif'), 8) || startsWith(bytes, ascii('avis'), 8))
  )
    return 'image/avif';
  if (startsWith(bytes, ascii('BM'))) return 'image/bmp';
  if (declared.split(';')[0].trim().toLowerCase() === 'image/svg+xml') return 'image/svg+xml';
  throw new Error(
    'its bytes are not a png, jpeg, gif, webp, avif or bmp file, and it is not declared image/svg+xml'
  );
}

/** A cursor over a transaction's bytes; any read past its end is a transaction cut short. */
class Bytes {
  at = 0;
  constructor(readonly b: Uint8Array) {}
  take(n: number): Uint8Array {
    if (n < 0 || this.at + n > this.b.length) throw new Error('cut short');
    const out = this.b.subarray(this.at, this.at + n);
    this.at += n;
    return out;
  }
  varint(): number {
    const first = this.take(1)[0];
    if (first < 0xfd) return first;
    const wide = this.take(first === 0xfd ? 2 : first === 0xfe ? 4 : 8);
    let n = 0;
    for (let i = wide.length - 1; i >= 0; i--) n = n * 256 + wide[i];
    if (!Number.isSafeInteger(n)) throw new Error('a count past any transaction');
    return n;
  }
}

/** The parts of a transaction this file reads: its id, made here, and every input's witness. */
function parseTransaction(raw: Uint8Array): { txid: string; witnesses: Uint8Array[][] } {
  const r = new Bytes(raw);
  try {
    const version = r.take(4);
    const segwit = raw[r.at] === 0x00 && raw[r.at + 1] === 0x01;
    if (segwit) r.take(2);
    const body = r.at;
    const inputs = r.varint();
    for (let i = 0; i < inputs; i++) {
      r.take(36);
      r.take(r.varint());
      r.take(4);
    }
    const outputs = r.varint();
    for (let i = 0; i < outputs; i++) {
      r.take(8);
      r.take(r.varint());
    }
    const bodyEnd = r.at;
    const witnesses: Uint8Array[][] = [];
    if (segwit)
      for (let i = 0; i < inputs; i++) {
        const items = r.varint();
        const stack: Uint8Array[] = [];
        for (let k = 0; k < items; k++) stack.push(r.take(r.varint()));
        witnesses.push(stack);
      }
    const locktime = r.take(4);
    if (r.at !== raw.length) throw new Error(`${raw.length - r.at} bytes after its lock time`);
    // the id: the double SHA-256 of the transaction without its witness, its bytes reversed
    const stripped = new Uint8Array(4 + (bodyEnd - body) + 4);
    stripped.set(version, 0);
    stripped.set(raw.subarray(body, bodyEnd), 4);
    stripped.set(locktime, 4 + (bodyEnd - body));
    return { txid: hexOf(sha256(sha256(stripped)).reverse()), witnesses };
  } catch (e) {
    throw new Error(`not a whole Bitcoin transaction (${(e as Error).message})`);
  }
}

type Op = { op: number; data: Uint8Array | null };

/** A script's operations, a push with its data; null for bytes that are no script (a signature). */
function scriptOps(script: Uint8Array): Op[] | null {
  const r = new Bytes(script);
  const ops: Op[] = [];
  try {
    while (r.at < script.length) {
      const op = r.take(1)[0];
      if (op === 0x00) ops.push({ op, data: new Uint8Array(0) });
      else if (op <= 0x4b) ops.push({ op, data: r.take(op) });
      else if (op <= 0x4e) {
        const size = r.take(op === 0x4c ? 1 : op === 0x4d ? 2 : 4);
        let n = 0;
        for (let i = size.length - 1; i >= 0; i--) n = n * 256 + size[i];
        ops.push({ op, data: r.take(n) });
      } else if (op >= 0x51 && op <= 0x60) ops.push({ op, data: Uint8Array.of(op - 0x50) });
      else ops.push({ op, data: null });
    }
  } catch {
    return null;
  }
  return ops;
}

const DOB_TAG = ascii('DOB');
const OP_IF = 0x63;
const OP_ENDIF = 0x68;

/**
 * The script a taproot input ran, from its witness (fix round, READ-M M9: every stack item was
 * read as a script, so an envelope planted in a signature or an argument was counted): an annex
 * (a last item starting 0x50, with two items or more) is dropped, the control block is the last
 * item, the script the one before it. A key-path spend (one item) ran no script.
 */
function scriptThatRan(stack: readonly Uint8Array[]): Uint8Array | null {
  const items =
    stack.length >= 2 && stack[stack.length - 1][0] === 0x50 ? stack.slice(0, -1) : stack;
  return items.length >= 2 ? items[items.length - 2] : null;
}

/**
 * Every DOB envelope in a script, in order: its content type and its body. An envelope holding an
 * operation that is no push, or one left unclosed, is no envelope (READ-M M9: it failed the whole
 * transaction, whichever inscription was asked for); the scan goes on after it.
 */
function envelopes(script: Uint8Array): { contentType: string; body: Uint8Array<ArrayBuffer> }[] {
  const ops = scriptOps(script);
  if (!ops) return [];
  const found: { contentType: string; body: Uint8Array<ArrayBuffer> }[] = [];
  for (let i = 0; i + 2 < ops.length; i++) {
    const tag = ops[i + 2].data;
    if (
      ops[i].op !== 0x00 ||
      ops[i + 1].op !== OP_IF ||
      !tag ||
      tag.length !== DOB_TAG.length ||
      !startsWith(tag, DOB_TAG)
    )
      continue;
    let contentType = '';
    const parts: Uint8Array[] = [];
    let j = i + 3;
    let inBody = false;
    let valid = true;
    for (; j < ops.length && ops[j].op !== OP_ENDIF; j++) {
      const data = ops[j].data;
      if (data === null) {
        valid = false;
        break;
      }
      if (inBody) parts.push(data);
      else if (data.length === 0) inBody = true;
      else {
        const value = ops[j + 1]?.data;
        if (!value) {
          valid = false;
          break;
        }
        j += 1;
        if (data.length === 1 && data[0] === 1) contentType = new TextDecoder().decode(value);
      }
    }
    if (!valid || j >= ops.length) continue;
    const body = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    parts.reduce((at, p) => (body.set(p, at), at + p.length), 0);
    found.push({ contentType, body });
    i = j;
  }
  return found;
}

/**
 * The image an inscription holds, read from its transaction's raw hex as the host sent it: the
 * answer must hash to the txid CKB names (which a forged witness also does: see this file's head),
 * hold the n-th DOB envelope, and that envelope's file must be an image.
 */
export function readInscription(rawHex: string, inscription: BtcfsInscription): InscriptionFile {
  const raw = hexBytes(rawHex.trim());
  if (raw === null) throw new Error('not a whole Bitcoin transaction (no hex)');
  const { txid, witnesses } = parseTransaction(raw);
  // a refusal of an answer that is plainly another transaction, no check of the picture: the id
  // covers no byte of the witness the picture is in (see this file's head)
  if (txid !== inscription.txid)
    throw new Error(`the transaction sent is ${txid}, not ${inscription.txid}`);
  // per input, in the script that ran, in input order (READ-M M9)
  const all = witnesses.flatMap((stack) => {
    const script = scriptThatRan(stack);
    return script ? envelopes(script) : [];
  });
  const file = all[inscription.index];
  if (!file)
    throw new Error(
      `it holds no inscription i${inscription.index} (${all.length} DOB envelope${all.length === 1 ? '' : 's'})`
    );
  let mediaType: string;
  try {
    mediaType = imageType(file.contentType, file.body);
  } catch (refused) {
    throw new Error(`inscription i${inscription.index}: ${(refused as Error).message}`);
  }
  return { mediaType, bytes: file.body };
}

/**
 * The longest answer a Bitcoin transaction can be, in hex characters (fix round, READ-M M7): a
 * transaction is at most 4,000,000 bytes, a block's whole weight. An answer past it is no
 * transaction, and is not read further.
 */
export const MAX_TX_HEX = 8_000_000;

/** A hex digit's value, -1 for anything else. */
const nibble = (c: number) =>
  c >= 48 && c <= 57 ? c - 48 : c >= 97 && c <= 102 ? c - 87 : c >= 65 && c <= 70 ? c - 55 : -1;

/** Whole bytes from hex, by a loop (a regular expression overflowed the stack at 4 MB, M7). */
function hexBytes(text: string): Uint8Array<ArrayBuffer> | null {
  if (text.length === 0 || text.length % 2 !== 0) return null;
  const out = new Uint8Array(text.length / 2);
  for (let at = 0; at < out.length; at++) {
    const high = nibble(text.charCodeAt(2 * at));
    const low = nibble(text.charCodeAt(2 * at + 1));
    if (high < 0 || low < 0) return null;
    out[at] = high * 16 + low;
  }
  return out;
}

/**
 * An answer's text, read no further than a Bitcoin transaction can be (`MAX_TX_HEX`) nor than what
 * is left of the plate's bound (`budget`: second fix round, READ-M2 M2-5; the plate's for its life,
 * third fix round, READ-M3 M3-6 a); each bound is named in the refusal it causes. A connection
 * that breaks while the host sends is said in this page's words (READ-M3 M3-6 c).
 */
async function boundedText(
  response: Response,
  budget: { left: number; total: number },
  signal: AbortSignal
): Promise<string> {
  const reader = response.body?.getReader();
  if (!reader) return '';
  const decoder = new TextDecoder();
  let text = '';
  for (;;) {
    let chunk: ReadableStreamReadResult<Uint8Array>;
    try {
      chunk = await reader.read();
    } catch (error) {
      // an abort (the click's, or the request's time limit) is the caller's to say
      if (signal.aborted) throw error;
      throw new Error(`${INSCRIPTION_HOST} stopped sending its answer`);
    }
    if (chunk.done) return text + decoder.decode();
    text += decoder.decode(chunk.value, { stream: true });
    if (text.length > MAX_TX_HEX) {
      await reader.cancel();
      throw new Refused(
        `the answer is longer than a Bitcoin transaction can be (${MAX_TX_HEX.toLocaleString('en-US')} hex characters)`
      );
    }
    if (text.length > budget.left) {
      await reader.cancel();
      throw new Refused(
        `the picture’s answers are longer than this page reads for one picture (${budget.total.toLocaleString('en-US')} hex characters)`
      );
    }
  }
}

/**
 * One GET, on the reader's click: a transaction's raw hex, read as the host sends it, within what
 * is left of the plate's bound (`budget`, taken from as it is read). `answered` hears the host's
 * answer begin (its status and headers), so a time limit met after it is said as an answer not
 * finished (READ-M3 M3-6 b); a request that reaches no host is said as that, by name (M3-6 c: it was
 * the browser's own text, "Failed to fetch" in Chrome, "Load failed" in Safari).
 */
export async function fetchTransactionHex(
  txid: string,
  network: string,
  signal: AbortSignal,
  budget: { left: number; total: number },
  answered: () => void = () => {}
): Promise<string> {
  const url = inscriptionTxUrl(txid, network);
  if (url === null) throw new Refused(`no host is established for ${network} inscriptions`);
  let response: Response;
  try {
    response = await fetch(url, {
      signal,
      referrerPolicy: 'no-referrer',
      credentials: 'omit',
      cache: 'no-store',
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw new Error(`${INSCRIPTION_HOST} could not be reached`);
  }
  answered();
  if (!response.ok) throw new Error(`${INSCRIPTION_HOST} answered ${response.status}`);
  const text = await boundedText(response, budget, signal);
  budget.left -= text.length;
  return text;
}

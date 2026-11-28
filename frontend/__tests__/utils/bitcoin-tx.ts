import { createHash } from 'node:crypto';

/**
 * A Bitcoin transaction built for a test, byte by byte, its id computed by Node's own SHA-256: one
 * taproot input whose script carries DOB envelopes (lib/btcfs-inscription.ts reads them).
 */
export const bytes = (...parts: (number[] | Uint8Array | string)[]) => {
  const out: number[] = [];
  // a loop, not a spread: a part of megabytes is more arguments than a call takes
  for (const p of parts)
    for (const b of typeof p === 'string' ? new TextEncoder().encode(p) : p) out.push(b);
  return Uint8Array.from(out);
};
export const hex = (b: Uint8Array) =>
  Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
const le32 = (n: number) => [n & 0xff, (n >>> 8) & 0xff, (n >>> 16) & 0xff, (n >>> 24) & 0xff];
/** A push of `data`: direct under 76 bytes, else PUSHDATA1 / PUSHDATA2. */
const push = (data: Uint8Array | number[]) => {
  const d = Array.from(data);
  if (d.length === 0) return [0x00];
  if (d.length < 0x4c) return [d.length, ...d];
  if (d.length <= 0xff) return [0x4c, d.length, ...d];
  return [0x4d, d.length & 0xff, d.length >> 8, ...d];
};
const varint = (n: number) =>
  n < 0xfd ? [n] : n <= 0xffff ? [0xfd, n & 0xff, n >> 8] : [0xfe, ...le32(n)];
const withLength = (b: Uint8Array | number[]) => {
  const out = varint(b.length);
  for (const x of b) out.push(x);
  return out;
};
/** A DOB envelope: OP_0 OP_IF "DOB" 1 <content type> OP_0 <body pushes…> OP_ENDIF. */
export const envelope = (contentType: string, body: Uint8Array, chunk = 520) => {
  const pushes: number[] = [];
  for (let at = 0; at < body.length; at += chunk) pushes.push(...push(body.slice(at, at + chunk)));
  return [
    0x00,
    0x63,
    ...push(bytes('DOB')),
    ...push([0x01]),
    ...push(bytes(contentType)),
    0x00,
    ...pushes,
    0x68,
  ];
};
/**
 * A taproot script-path spend whose first input's script carries `envelopes`; returns its raw hex
 * and its id. Each input's witness is the signature, `stack` (further items before the script, none
 * by default; the first input only), the script, its control block and, with `annex`, an annex
 * (0x50…) last. `prevout` fills the first input's out point (another value, another id: the id
 * covers no witness); `more` adds inputs after it, each a script of its own envelopes.
 */
export function transaction(
  scriptEnvelopes: number[][],
  {
    stack = [],
    annex = false,
    prevout = 0x11,
    more = [],
  }: { stack?: number[][]; annex?: boolean; prevout?: number; more?: number[][][] } = {}
) {
  const script = (envelopes: number[][]) =>
    bytes(push(new Uint8Array(32).fill(7)), [0xac], ...envelopes);
  const version = le32(2);
  const inputs = [1 + more.length];
  [prevout, ...more.map((_, i) => 0x31 + i)].forEach((fill) =>
    inputs.push(...new Array(32).fill(fill), ...le32(0), 0x00, ...le32(0xffffffff))
  );
  const outputs = [1, ...new Array(8).fill(0), ...withLength(new Array(22).fill(0x51))];
  const stackOf = (envelopes: number[][], first: boolean) => {
    const items = [
      new Array(64).fill(0x22),
      ...(first ? stack : []),
      script(envelopes),
      new Array(33).fill(0xc1),
      ...(first && annex ? [[0x50, 1, 2, 3]] : []),
    ];
    const out = [items.length];
    for (const item of items) for (const b of withLength(item)) out.push(b);
    return out;
  };
  const witness: number[] = [];
  for (const [i, envelopes] of [scriptEnvelopes, ...more].entries())
    for (const b of stackOf(envelopes, i === 0)) witness.push(b);
  const locktime = le32(0);
  const raw = bytes(version, [0x00, 0x01], inputs, outputs, witness, locktime);
  const stripped = bytes(version, inputs, outputs, locktime);
  const id = Buffer.from(
    createHash('sha256').update(createHash('sha256').update(stripped).digest()).digest()
  )
    .reverse()
    .toString('hex');
  return { raw: hex(raw), txid: id };
}

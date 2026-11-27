import { createHash } from 'node:crypto';

/**
 * A Bitcoin transaction built for a test, byte by byte, its id computed by Node's own SHA-256: one
 * taproot input whose script carries DOB envelopes (lib/btcfs-inscription.ts reads them).
 */
export const bytes = (...parts: (number[] | Uint8Array | string)[]) => {
  const out: number[] = [];
  for (const p of parts)
    if (typeof p === 'string') out.push(...new TextEncoder().encode(p));
    else out.push(...p);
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
const varint = (n: number) => (n < 0xfd ? [n] : [0xfd, n & 0xff, n >> 8]);
const withLength = (b: Uint8Array | number[]) => [...varint(b.length), ...Array.from(b)];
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
/** A one-input taproot spend whose script carries `envelopes`; returns its raw hex and its id. */
export function transaction(scriptEnvelopes: number[][]) {
  const tapscript = Uint8Array.from([
    ...push(new Uint8Array(32).fill(7)),
    0xac,
    ...scriptEnvelopes.flat(),
  ]);
  const version = le32(2);
  const inputs = [1, ...new Array(32).fill(0x11), ...le32(0), 0x00, ...le32(0xffffffff)];
  const outputs = [1, ...new Array(8).fill(0), ...withLength(new Array(22).fill(0x51))];
  const witness = [
    3,
    ...withLength(new Array(64).fill(0x22)),
    ...withLength(tapscript),
    ...withLength(new Array(33).fill(0xc1)),
  ];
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

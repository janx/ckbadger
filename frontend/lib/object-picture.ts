/**
 * Where an object's picture is, when it is not on CKB (polish 2026-11-26, finding 4.6, ruling 5:
 * the page says where the image is; one click loads it in place; nothing is remembered). The one
 * place that decides it, for a Spore object and an m-NFT class's renderer alike. The rule, in this
 * order, each step final (`objectPicture`; third fix round, READ-M3 M3-8 c):
 *
 * - a DOB/1 decoder's `IMAGE` trait that opens an SVG decides alone: read by the browser's XML
 *   parser (`readSvg`, at most `IMAGE_TRAIT_CHARS`), its layers are the addresses off CKB its
 *   `image` and `feImage` elements draw (a `<use>` is no layer: a part this page does not draw,
 *   said). Layers that are all Bitcoin inscriptions make a picture the page draws on a click
 *   (`layered`); a layer anywhere else makes one that is said, not loaded (`elsewhere`); an SVG
 *   with no layer off CKB is none (the page draws what it can from CKB, `onCkb` where it has a
 *   `<use>` off CKB); one the parser cannot read is said so (`unreadable`);
 * - else a DOB/0's render hint names it: `prev.bg` with `prev.type` "image" (`pictureAt`);
 * - else there is none. A media source the indexer found in a content's text or a trait's words
 *   names no picture (second fix round, READ-M2 M2-4: the last branch that took one is gone).
 *
 * An address (`pictureAt`) is then one Bitcoin inscription, a file at an http(s) address, or
 * somewhere this page names no way to load from (IPFS, Arweave, a list of inscriptions that names
 * no one picture). A `data:` or `ckbfs:` address is the cell's own bytes, or a file on CKB: never
 * a picture elsewhere. The caller (`ObjectMedia`) draws what it can from CKB (the cell's own image
 * or SVG, the decoder's stored image, its render) only where this rule names no picture and reads
 * no `IMAGE` it cannot read.
 */
import { parseBtcfsUri, type BtcfsInscription } from '@/lib/btcfs';
import {
  fetchTransactionHex,
  readInscription,
  Refused,
  type InscriptionFile,
} from '@/lib/btcfs-inscription';

export type ObjectPicture =
  | { kind: 'inscription'; inscription: BtcfsInscription }
  | {
      kind: 'layered';
      markup: string;
      layers: BtcfsInscription[];
      /**
       * The SVG's `<use>` elements whose address is off CKB: parts this page does not draw (an
       * SVG drawn as an image draws no `<use>` of a `data:` address: established in Chrome, the
       * fourth fix round's probe), said on the plate (READ-M4 M4-5).
       */
      undrawnParts: number;
    }
  | { kind: 'web'; url: string; host: string }
  | { kind: 'elsewhere'; uri: string };

/** The schemes whose bytes are on CKB: a `data:` address is the cell's own bytes, `ckbfs:` a cell's. */
const ON_CKB = /^(data|ckbfs):/i;
/** The schemes the page names as somewhere it does not load from. */
const ELSEWHERE = /^(ipfs|ipns|ar|btcfs):/i;

/**
 * A picture at one address: an inscription, a web file, or elsewhere; null for an address whose
 * bytes are on CKB (`data:`, `ckbfs:`) and for text that is no address at all (an m-NFT class's
 * renderer of plain words).
 */
export function pictureAt(uri: string): ObjectPicture | null {
  const value = uri.trim();
  if (ON_CKB.test(value)) return null;
  const inscription = parseBtcfsUri(value);
  if (inscription) return { kind: 'inscription', inscription };
  // an http(s) address is parsed once (fix round, READ-M M3: `http://` alone, a port of 99999 or
  // an upper-case scheme threw in render and took the page down); one that does not parse names no
  // file, and is no picture (second fix round, READ-M2 M2-10: it read "a file outside CKB, http://")
  if (/^https?:/i.test(value)) {
    let url: URL;
    try {
      url = new URL(value);
    } catch {
      return null;
    }
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    return { kind: 'web', url: url.href, host: url.host };
  }
  if (ELSEWHERE.test(value)) return { kind: 'elsewhere', uri: value };
  return null;
}

/** Whether a trait's head opens an SVG document (its root `svg`, with or without a prefix). */
const SVG = /^\s*(<\?xml[^>]*>\s*)?<([A-Za-z_][\w.-]*:)?svg[\s>]/;
const SVG_NS = 'http://www.w3.org/2000/svg';
const XLINK_NS = 'http://www.w3.org/1999/xlink';

/**
 * The longest `IMAGE` trait this page reads: 262,144 characters (256 KB, the bound of an SVG the
 * page draws from a cell; the live ones run from 214 to 22,883). A longer one is said unreadable.
 */
export const IMAGE_TRAIT_CHARS = 262_144;

/** What the rule says of an object's picture: a picture, or an `IMAGE` trait it cannot read. */
export type PictureReading =
  | ObjectPicture
  | { kind: 'unreadable'; why: string }
  /**
   * An SVG whose only parts off CKB are `<use>`s, which this page does not draw: drawn from CKB,
   * the parts said (fifth round, READ-M5 M5-5: it was "a file outside CKB", by the `<use>`'s
   * address, and nothing was drawn).
   */
  | { kind: 'onCkb'; undrawnParts: number };

/**
 * An `IMAGE` trait read by the browser's own XML parser (third fix round, READ-M3 M3-4 with M3-7):
 * a document of its own, never inserted anywhere, so it loads nothing and runs nothing (established
 * in Chrome: no connection to a listener from an `<image>`, a `<use>`, a `<script>`, an XHTML
 * `<img>`, an `@import`, an `xml-stylesheet`, an external entity or DTD; an entity bomb is a parse
 * error), in linear time (a 1 MB adversarial text 5 ms in Chrome). It replaced an expression that
 * ran in quadratic time in render (438 KB: 5.4 s) and read comments, CDATA and upper case as layers.
 */
function readSvg(markup: string): Document | string {
  if (markup.length > IMAGE_TRAIT_CHARS)
    return `its IMAGE trait is longer than this page reads (${IMAGE_TRAIT_CHARS.toLocaleString('en-US')} characters)`;
  const doc = new DOMParser().parseFromString(markup, 'image/svg+xml');
  const root = doc.documentElement;
  // the parser's error, by the namespace each realm writes it in (Mozilla's, the test realm's and
  // Firefox's, as the root; XHTML's, Chrome's and Safari's, under an XHTML root): an SVG may hold
  // an element of its own named parsererror (fourth fix round, READ-M4 M4-5)
  if (
    PARSE_ERROR_NS.some((ns) => doc.getElementsByTagNameNS(ns, 'parsererror').length > 0) ||
    root?.localName !== 'svg' ||
    root.namespaceURI !== SVG_NS
  )
    return 'its IMAGE trait is not well-formed SVG';
  return doc;
}

/** The namespaces a parser writes its error element in. */
const PARSE_ERROR_NS = [
  'http://www.mozilla.org/newlayout/xml/parsererror.xml',
  'http://www.w3.org/1999/xhtml',
];

/** An address with a scheme (`btcfs:`, `https:`, `data:`): one that can name a file. */
const SCHEME = /^[a-z][a-z0-9+.-]*:/i;

/**
 * An element's address, as a browser draws it: its `href`, else its `xlink:href`, trimmed; null
 * where it has neither.
 */
function addressOf(element: Element): Attr | null {
  return element.getAttributeNodeNS(null, 'href') ?? element.getAttributeNodeNS(XLINK_NS, 'href');
}

/** Whether an address names a file off CKB: a scheme, and not the cell's own bytes. */
const offCkb = (address: string) => SCHEME.test(address) && !ON_CKB.test(address);

/**
 * A layer of a DOB/1 SVG: an `image` or `feImage` element in the SVG namespace, as XML reads it
 * (any prefix, character references decoded), whose address names a file off CKB: its `href`, else
 * its `xlink:href` (the order a browser draws them in), with a scheme (fourth fix round, READ-M4
 * M4-5: an empty or scheme-less address named "a file outside CKB, ."). A `<use>` is no layer: an
 * SVG drawn as an image draws no `<use>` of a `data:` address (`undrawnUses`).
 */
function layerElements(doc: Document): { element: Element; attribute: Attr }[] {
  const out: { element: Element; attribute: Attr }[] = [];
  for (const name of ['image', 'feImage'])
    for (const element of Array.from(doc.getElementsByTagNameNS(SVG_NS, name))) {
      const attribute = addressOf(element);
      if (attribute && offCkb(attribute.value.trim())) out.push({ element, attribute });
    }
  return out;
}

/** The addresses off CKB of an SVG's `<use>` elements: parts this page does not draw. */
function undrawnUses(doc: Document): string[] {
  return Array.from(doc.getElementsByTagNameNS(SVG_NS, 'use'))
    .map((element) => addressOf(element)?.value.trim() ?? '')
    .filter(offCkb);
}

/** Each `IMAGE` text read once (memoised by the text; a few kept, the oldest dropped first). */
const READ = new Map<string, PictureReading | null>();
const READ_KEPT = 16;

/** The picture a DOB/1 decoder's SVG draws: null when it draws nothing from off CKB. */
function layeredPicture(markup: string): PictureReading | null {
  const known = READ.get(markup);
  if (known !== undefined) return known;
  const reading = readImageTrait(markup);
  if (READ.size >= READ_KEPT) READ.delete(READ.keys().next().value!);
  READ.set(markup, reading);
  return reading;
}

function readImageTrait(markup: string): PictureReading | null {
  const doc = readSvg(markup);
  if (typeof doc === 'string') return { kind: 'unreadable', why: doc };
  const external = layerElements(doc).map(({ attribute }) => attribute.value.trim());
  const uses = undrawnUses(doc);
  // a picture whose only parts off CKB are <use>s: drawn from CKB, the parts said (READ-M5 M5-5)
  if (external.length === 0)
    return uses.length > 0 ? { kind: 'onCkb', undrawnParts: uses.length } : null;
  const layers: BtcfsInscription[] = [];
  for (const href of external) {
    const inscription = parseBtcfsUri(href);
    if (!inscription) return { kind: 'elsewhere', uri: href };
    if (!layers.some((l) => l.txid === inscription.txid && l.index === inscription.index))
      layers.push(inscription);
  }
  return { kind: 'layered', markup, layers, undrawnParts: uses.length };
}

/**
 * The ckbfs:// address a DOB/0's render hint names its picture at (`prev.bg` with `prev.type`
 * "image"), or null: a picture on CKB this page does not draw, said where it is (second fix round,
 * READ-M2 M2-10: 543 objects of four Nervape collections in the live sample read "No renderable
 * media available.").
 */
export function onCkbAt(
  traits: readonly { name: string; value: string }[] | undefined
): string | null {
  const trait = (name: string) => traits?.find((t) => t.name === name)?.value;
  const background = trait('prev.bg')?.trim();
  return trait('prev.type') === 'image' &&
    background !== undefined &&
    /^ckbfs:\/\//i.test(background)
    ? background
    : null;
}

/**
 * Where a Spore object's picture is, from its decoded traits (undefined while they are not read, or
 * for an object that is no DOB): a DOB/1 decoder's `IMAGE` SVG over its layers, then a DOB/0's
 * render hint `prev.bg` (with `prev.type` "image"), then nothing; null when its picture is not off
 * CKB. There is no last branch (second fix round, READ-M2 M2-4): a media source the indexer found
 * in a trait's text met no live object and could still call a link a picture.
 */
export function objectPicture(
  traits: readonly { name: string; value: string }[] | undefined
): PictureReading | null {
  const trait = (name: string) => traits?.find((t) => t.name === name)?.value;
  const image = trait('IMAGE');
  // whether it is an SVG, read from its head alone: the expression never meets the whole text
  if (image !== undefined && SVG.test(image.slice(0, 1024))) return layeredPicture(image);
  const background = trait('prev.bg');
  if (trait('prev.type') === 'image' && background !== undefined) return pictureAt(background);
  return null;
}

/** A file's bytes as a `data:` address, for a layer written into its SVG. */
function dataUrl(mediaType: string, bytes: Uint8Array): string {
  let binary = '';
  for (let at = 0; at < bytes.length; at += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return `data:${mediaType};base64,${btoa(binary)}`;
}

/** The length of `dataUrl(mediaType, bytes)` for `length` bytes, without making it. */
function dataUrlChars(mediaType: string, length: number): number {
  return `data:${mediaType};base64,`.length + 4 * Math.ceil(length / 3);
}

/** A layer's key among the files a plate has read: its transaction and its index. */
export const layerKey = (layer: BtcfsInscription) => `${layer.txid}i${layer.index}`;

/** What a plate has read, by layer (`layerKey`): kept across its clicks (READ-M2 M2-5). */
export type ReadFiles = Map<string, InscriptionFile>;

/** The inscriptions a picture is read from: the one, or the layers, each once. */
export function pictureLayers(
  picture: Extract<ObjectPicture, { kind: 'inscription' | 'layered' }>
): BtcfsInscription[] {
  return picture.kind === 'inscription' ? [picture.inscription] : picture.layers;
}

/**
 * How long one request waits for its answer (second fix round, READ-M2 M2-5: one 30 s limit stood
 * over the whole click, so nine layers at four seconds each could never load, and the next click
 * began again from the first). 20 s: a standard transaction is at most 400 KB, a few seconds on a
 * slow line.
 */
export const REQUEST_LIMIT_MS = 20_000;

/**
 * The most hex characters one plate reads across its answers, for its life: 16,000,000, two
 * transactions as large as a block holds (each answer is bounded on its own at 8,000,000,
 * `MAX_TX_HEX`). What the plate holds counts, so a click after a failure does not begin it anew
 * (third fix round, READ-M3 M3-6 a: it was a click's, so three clicks held 35,080 of a bound of
 * 16,000 scaled); a plate reads at most this, asks at most 16 transactions (`PICTURE_LAYERS`),
 * each request at most 20 s, and composes at most `PICTURE_COMPOSED_CHARS`.
 */
export const PICTURE_HEX = 16_000_000;

/**
 * The longest SVG a plate composes: 16,000,000 characters, its exact length counted before it is
 * made (fourth fix round, READ-M4 M4-2: the bounds above are of what is read, and a trait of
 * 262,144 characters can name one inscription in 2,900 elements, so a 20 KB file made an SVG of
 * 77 MB): the trait serialized as the plate will write it with every layer's address emptied (its
 * escapes included), plus, for every layer ELEMENT, the `data:` address written into it, whose
 * characters need no escape (fifth round, READ-M5 M5-3: the count added the addresses to the
 * trait as written, the replaced ones and no escape counted). Room for every layer `PICTURE_HEX`
 * lets in drawn once (8,000,000 bytes as base64 is 10,666,668 characters) and the trait; a picture
 * past it is refused by name, nothing composed. The `<img>`'s `src` is the SVG's UTF-8 bytes as
 * base64 again, four thirds of them: about 21,333,336 characters for 16,000,000 ASCII ones (a
 * character of the trait outside ASCII is two or three bytes).
 */
export const PICTURE_COMPOSED_CHARS = 16_000_000;

/** What a plate has left of `PICTURE_HEX`, taken from as its answers are read. */
export interface PictureBudget {
  left: number;
  total: number;
}

/** A plate's bound, whole: made once for the plate's life. */
export const pictureBudget = (): PictureBudget => ({ left: PICTURE_HEX, total: PICTURE_HEX });

/**
 * A request that had no answer within `REQUEST_LIMIT_MS`; `answered` when the host's answer had
 * begun and was not finished (READ-M3 M3-6 b).
 */
export class RequestTimeout extends Error {
  constructor(readonly answered: boolean) {
    super(
      `${answered ? 'answer not finished' : 'no answer'} within ${REQUEST_LIMIT_MS / 1000} seconds`
    );
  }
}

/** `run`, with its own time limit and the click's abort joined to it. */
async function oneRequest<T>(
  click: AbortSignal,
  run: (signal: AbortSignal, answered: () => void) => Promise<T>
) {
  const own = new AbortController();
  const stop = () => own.abort();
  click.addEventListener('abort', stop);
  let late = false;
  let answered = false;
  const timer = setTimeout(() => {
    late = true;
    own.abort();
  }, REQUEST_LIMIT_MS);
  try {
    return await run(own.signal, () => {
      answered = true;
    });
  } catch (error) {
    if (late) throw new RequestTimeout(answered);
    throw error;
  } finally {
    clearTimeout(timer);
    click.removeEventListener('abort', stop);
  }
}

/**
 * Reads, on the reader's click (`OffChainPicture`), the layers of a picture not yet in `files`:
 * each transaction once (the layers grouped by it; two layers of one transaction were two GETs of
 * it), one request at a time, each with its own time limit, the click's bytes bounded
 * (`PICTURE_HEX`, the plate's `budget` for its life); `onRead` hears how many of the picture's layers are read after each answer. A
 * failure ends the read; what was read stays in `files` for the next click (READ-M2 M2-5). Each
 * inscription is read out of its transaction as the host sent it (`readInscription`).
 */
export async function readLayers(
  picture: Extract<ObjectPicture, { kind: 'inscription' | 'layered' }>,
  network: string,
  files: ReadFiles,
  budget: PictureBudget,
  signal: AbortSignal,
  onRead: (read: number) => void,
  onAsk: () => void = () => {}
): Promise<void> {
  const layers = pictureLayers(picture);
  // a bounded number of layers (fix round, READ-M M7)
  if (layers.length > PICTURE_LAYERS)
    throw new Refused(
      `the picture names ${layers.length} layers; this page reads at most ${PICTURE_LAYERS}`
    );
  const missing = new Map<string, BtcfsInscription[]>();
  for (const layer of layers)
    if (!files.has(layerKey(layer)))
      missing.set(layer.txid, [...(missing.get(layer.txid) ?? []), layer]);
  for (const [txid, wanted] of missing) {
    // the host is asked (the plate's words say so: READ-M4 M4-3)
    onAsk();
    const raw = await oneRequest(signal, (own, answered) =>
      fetchTransactionHex(txid, network, own, budget, answered)
    );
    for (const layer of wanted) {
      // the host's whole answer, refused: another click would ask for the same (READ-M3 M3-6 d)
      let file: InscriptionFile;
      try {
        file = readInscription(raw, layer);
      } catch (refused) {
        throw new Refused((refused as Error).message);
      }
      files.set(layerKey(layer), file);
    }
    onRead(layers.filter((layer) => files.has(layerKey(layer))).length);
  }
}

/**
 * The picture from its read files: an inscription's file, or a DOB/1 SVG with each of its layers
 * written into it as a `data:` address (an SVG drawn by an `<img>` loads nothing of its own, so its
 * layers must be in it): one address a distinct layer, and the whole counted against
 * `PICTURE_COMPOSED_CHARS` before anything is written.
 */
export function composePicture(
  picture: Extract<ObjectPicture, { kind: 'inscription' | 'layered' }>,
  files: ReadFiles
): PictureFile {
  const fileOf = (layer: BtcfsInscription) => {
    const file = files.get(layerKey(layer));
    if (!file) throw new Refused(`the layer ${layerKey(layer)} is not read`);
    return file;
  };
  if (picture.kind === 'inscription') return fileOf(picture.inscription);
  // each layer's address written as its file's data: address, into a document of the picture's
  // own text read anew (never inserted), then serialized: the SVG the plate's <img> draws
  const doc = readSvg(picture.markup);
  if (typeof doc === 'string') throw new Refused(doc);
  // each element's layer, and each distinct layer's address once (a length, then the address)
  const written: { attribute: Attr; key: string }[] = [];
  const addresses = new Map<string, { file: InscriptionFile; chars: number }>();
  let chars = 0;
  for (const { attribute } of layerElements(doc)) {
    const inscription = parseBtcfsUri(attribute.value.trim());
    if (!inscription) continue;
    if (!picture.layers.some((l) => l.txid === inscription.txid && l.index === inscription.index))
      throw new Refused(`a layer ${attribute.value} is not among the picture's layers`);
    const key = layerKey(inscription);
    let address = addresses.get(key);
    if (!address) {
      const file = fileOf(inscription);
      address = { file, chars: dataUrlChars(file.mediaType, file.bytes.length) };
      addresses.set(key, address);
    }
    chars += address.chars;
    written.push({ attribute, key });
  }
  // the rest of the SVG, exactly as it will be written: serialized with every address emptied (a
  // string of the trait's size, before any address is made)
  for (const { attribute } of written) attribute.value = '';
  chars += new XMLSerializer().serializeToString(doc).length;
  if (chars > PICTURE_COMPOSED_CHARS)
    throw new Refused(
      `its layers written into its SVG would be ${chars.toLocaleString('en-US')} characters, longer than this page draws (${PICTURE_COMPOSED_CHARS.toLocaleString('en-US')})`
    );
  const made = new Map<string, string>();
  for (const { attribute, key } of written) {
    let url = made.get(key);
    if (url === undefined) {
      const { file } = addresses.get(key)!;
      url = dataUrl(file.mediaType, file.bytes);
      made.set(key, url);
    }
    attribute.value = url;
  }
  const svg = new XMLSerializer().serializeToString(doc);
  return { mediaType: 'image/svg+xml', bytes: new TextEncoder().encode(svg) };
}

/** A picture's address, the one key of what a plate draws (fix round, READ-M M14). */
export function pictureAddress(picture: ObjectPicture): string {
  switch (picture.kind) {
    case 'inscription':
      return `btcfs://${picture.inscription.txid}i${picture.inscription.index}`;
    case 'layered':
      return `layered:${picture.markup}`;
    case 'web':
      return picture.url;
    case 'elsewhere':
      return picture.uri;
  }
}

/**
 * The most layers a click reads for one picture (fix round, READ-M M7): the DOB/1 pictures of the
 * live mainnet index name 1 to 9 (one object per collection, 2026-11-28); 16 leaves room and bounds
 * what one click can ask of another host.
 */
export const PICTURE_LAYERS = 16;

/** A picture's file, as the plate draws it: its image media type and its bytes. */
export interface PictureFile {
  mediaType: string;
  bytes: Uint8Array<ArrayBuffer>;
}

/** The raster types a plate draws from a `blob:` URL (READ-M2 M2-9). */
const RASTER = new Set([
  'image/png',
  'image/jpeg',
  'image/gif',
  'image/webp',
  'image/avif',
  'image/bmp',
]);

/**
 * The address the plate's `<img>` draws a file from (fix round, READ-M M6): an SVG as a `data:`
 * address, never a `blob:` URL of this site (opened in a tab by the browser's own menu, a `blob:`
 * URL is a document of this origin and its script runs; a `data:` address is no origin's); a raster
 * file of a closed list as a `blob:` URL, which the plate revokes (`objectUrl`); any other type is
 * refused by name (second fix round, READ-M2 M2-9: an `image/x+xml` blob is an XML document of this
 * origin).
 */
export function pictureSrc(file: PictureFile): { src: string; objectUrl: boolean } {
  if (file.mediaType === 'image/svg+xml')
    return { src: dataUrl(file.mediaType, file.bytes), objectUrl: false };
  if (!RASTER.has(file.mediaType)) throw new Refused(`this page draws no ${file.mediaType} file`);
  return {
    src: URL.createObjectURL(new Blob([file.bytes], { type: file.mediaType })),
    objectUrl: true,
  };
}

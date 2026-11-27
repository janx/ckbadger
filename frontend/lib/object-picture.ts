/**
 * Where an object's picture is, when it is not on CKB (polish 2026-11-26, finding 4.6, ruling 5:
 * the page says where the image is; one click loads it in place; nothing is remembered). The one
 * place that decides it, for a Spore object and an m-NFT class's renderer alike:
 *
 * - a DOB/1 picture is its decoder's SVG (the `IMAGE` output); its layers are the URIs it draws.
 *   Layers that are all Bitcoin inscriptions make a picture the page can draw on a click
 *   (`layered`); a layer anywhere else makes it a picture that is said, not loaded; an SVG with no
 *   layer off CKB is no off-chain picture (the page draws it from CKB);
 * - a DOB/0 picture is named by its render hints: `prev.type` "image", `prev.bg` the image;
 * - a picture the page draws from CKB (`drawsOnCkb`: the cell's own image or SVG, the decoder's
 *   stored image, its render) is no off-chain picture (fix round, READ-M M2: an on-chain SVG whose
 *   root names the xlink namespace lost its picture to "a file on a web server, www.w3.org");
 * - otherwise a source the API read out of a decoded DOB's traits (`DOB_TRAIT_SOURCES`), never a
 *   string found in a content (the indexer lists every URI-shaped string of a text-like content).
 *
 * A source is then one Bitcoin inscription, a file at an http(s) address, or somewhere this page
 * names no way to load from (IPFS, Arweave, a list of inscriptions that names no one picture). A
 * `data:` or `ckbfs:` address is the cell's own bytes, on CKB: never a picture elsewhere.
 */
import { parseBtcfsUri, type BtcfsInscription } from '@/lib/btcfs';
import { fetchInscription } from '@/lib/btcfs-inscription';
import type { SporeDetail } from '@/lib/api';

export type MediaProfile = NonNullable<SporeDetail['mediaProfile']>;

export type ObjectPicture =
  | { kind: 'inscription'; inscription: BtcfsInscription }
  | { kind: 'layered'; markup: string; layers: BtcfsInscription[] }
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
  // an upper-case scheme threw in render and took the page down); one that does not parse is said
  if (/^https?:/i.test(value)) {
    let url: URL;
    try {
      url = new URL(value);
    } catch {
      return { kind: 'elsewhere', uri: value };
    }
    if (url.protocol !== 'http:' && url.protocol !== 'https:')
      return { kind: 'elsewhere', uri: value };
    return { kind: 'web', url: url.href, host: url.host };
  }
  if (ELSEWHERE.test(value)) return { kind: 'elsewhere', uri: value };
  return null;
}

/**
 * The media profile's source locations that are a decoded DOB's trait values: the decode worker's
 * (`dob_decoded_trait`) and the indexer's own DOB/0 reading of the DNA (`dob0_trait`). Not taken:
 * `payload_text`, `payload_cid`, `content_type_param` (strings found in or about a content the
 * page may draw), `dob_svg` (a layer of a DOB/1 SVG, not the picture), `renderer` (an m-NFT's).
 */
export const DOB_TRAIT_SOURCES: ReadonlySet<string> = new Set(['dob_decoded_trait', 'dob0_trait']);

const SVG = /^\s*(<\?xml[^>]*>\s*)?<svg[\s>]/i;
const HREF = /\b(?:xlink:)?href\s*=\s*(["'])(.*?)\1/gi;

/** The picture a DOB/1 decoder's SVG draws: null when it draws nothing from off CKB. */
function layeredPicture(markup: string): ObjectPicture | null {
  const external = [...markup.matchAll(HREF)]
    .map((m) => m[2].trim())
    .filter((href) => !ON_CKB.test(href) && !href.startsWith('#'));
  if (external.length === 0) return null;
  const layers: BtcfsInscription[] = [];
  for (const href of external) {
    const inscription = parseBtcfsUri(href);
    if (!inscription) return { kind: 'elsewhere', uri: href };
    if (!layers.some((l) => l.txid === inscription.txid && l.index === inscription.index))
      layers.push(inscription);
  }
  return { kind: 'layered', markup, layers };
}

/**
 * Where a Spore object's picture is, from its media profile and its decoded traits (undefined while
 * they are not read, or for an object that is no DOB), given whether the page draws a picture of it
 * from CKB (`detectPreview`); null when its picture is not off CKB.
 */
export function objectPicture(
  profile: MediaProfile | null | undefined,
  traits: readonly { name: string; value: string }[] | undefined,
  drawsOnCkb: boolean
): ObjectPicture | null {
  const trait = (name: string) => traits?.find((t) => t.name === name)?.value;
  const image = trait('IMAGE');
  if (image !== undefined && SVG.test(image)) return layeredPicture(image);
  const background = trait('prev.bg');
  if (trait('prev.type') === 'image' && background !== undefined) return pictureAt(background);
  if (drawsOnCkb) return null;
  const source = profile?.sources.find(
    (s) => DOB_TRAIT_SOURCES.has(s.sourceLocation) && !ON_CKB.test(s.uri.trim())
  );
  return source ? pictureAt(source.uri) : null;
}

/** A file's bytes as a `data:` address, for a layer written into its SVG. */
function dataUrl(mediaType: string, bytes: Uint8Array): string {
  let binary = '';
  for (let at = 0; at < bytes.length; at += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return `data:${mediaType};base64,${btoa(binary)}`;
}

/**
 * The picture, read on the reader's click (`OffChainPicture`): an inscription's file, or a DOB/1
 * SVG with each of its layers read and written into it as a `data:` address (an SVG drawn by an
 * `<img>` loads nothing of its own, so its layers must be in it). Every inscription is read and
 * checked by `fetchInscription`; a layer that fails fails the picture.
 */
export async function fetchPicture(
  picture: Extract<ObjectPicture, { kind: 'inscription' | 'layered' }>,
  network: string,
  signal: AbortSignal
): Promise<PictureFile> {
  if (picture.kind === 'inscription') return fetchInscription(picture.inscription, network, signal);
  // a bounded number of layers, asked for one at a time (fix round, READ-M M7: every layer was asked
  // for at once, however many the picture named)
  if (picture.layers.length > PICTURE_LAYERS)
    throw new Error(
      `the picture names ${picture.layers.length} layers; this page reads at most ${PICTURE_LAYERS}`
    );
  const files: PictureFile[] = [];
  for (const layer of picture.layers) files.push(await fetchInscription(layer, network, signal));
  const svg = picture.markup.replace(HREF, (whole, _quote: string, href: string) => {
    const inscription = parseBtcfsUri(href.trim());
    if (!inscription) return whole;
    const at = picture.layers.findIndex(
      (l) => l.txid === inscription.txid && l.index === inscription.index
    );
    if (at < 0) throw new Error(`a layer ${href} is not among the picture's layers`);
    // a replacement by function: nothing in it is read as a pattern (`$&`; READ-M M6)
    return whole.replace(href, () => dataUrl(files[at].mediaType, files[at].bytes));
  });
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

/**
 * The address the plate's `<img>` draws a file from (fix round, READ-M M6): an SVG as a `data:`
 * address, never a `blob:` URL of this site (opened in a tab by the browser's own menu, a `blob:`
 * URL is a document of this origin and its script runs; a `data:` address is no origin's); a raster
 * file as a `blob:` URL, which the plate revokes (`objectUrl`).
 */
export function pictureSrc(file: PictureFile): { src: string; objectUrl: boolean } {
  if (file.mediaType === 'image/svg+xml')
    return { src: dataUrl(file.mediaType, file.bytes), objectUrl: false };
  return {
    src: URL.createObjectURL(new Blob([file.bytes], { type: file.mediaType })),
    objectUrl: true,
  };
}

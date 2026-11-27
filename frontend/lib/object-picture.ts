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
 * - otherwise the media profile's first source (the API's reading of the content).
 *
 * A source is then one Bitcoin inscription, a file at an http(s) address, or somewhere this page
 * names no way to load from (IPFS, Arweave, a list of inscriptions that names no one picture).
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

/** A picture at one URI: an inscription, a web file, or elsewhere. */
export function pictureAt(uri: string): ObjectPicture {
  const value = uri.trim();
  const inscription = parseBtcfsUri(value);
  if (inscription) return { kind: 'inscription', inscription };
  if (/^https?:\/\//i.test(value)) return { kind: 'web', url: value, host: new URL(value).host };
  return { kind: 'elsewhere', uri: value };
}

const SVG = /^\s*(<\?xml[^>]*>\s*)?<svg[\s>]/i;
const HREF = /\b(?:xlink:)?href\s*=\s*(["'])(.*?)\1/gi;

/** The picture a DOB/1 decoder's SVG draws: null when it draws nothing from off CKB. */
function layeredPicture(markup: string): ObjectPicture | null {
  const external = [...markup.matchAll(HREF)]
    .map((m) => m[2].trim())
    .filter((href) => !/^data:/i.test(href) && !href.startsWith('#'));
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
 * they are not read, or for an object that is no DOB); null when its picture is not off CKB.
 */
export function objectPicture(
  profile: MediaProfile | null | undefined,
  traits: readonly { name: string; value: string }[] | undefined
): ObjectPicture | null {
  const trait = (name: string) => traits?.find((t) => t.name === name)?.value;
  const image = trait('IMAGE');
  if (image !== undefined && SVG.test(image)) return layeredPicture(image);
  const background = trait('prev.bg');
  if (trait('prev.type') === 'image' && background !== undefined) return pictureAt(background);
  const first = profile?.sources[0];
  return first ? pictureAt(first.uri) : null;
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
): Promise<Blob> {
  if (picture.kind === 'inscription') {
    const file = await fetchInscription(picture.inscription, network, signal);
    return new Blob([file.bytes], { type: file.mediaType });
  }
  const files = await Promise.all(
    picture.layers.map((layer) => fetchInscription(layer, network, signal))
  );
  const svg = picture.markup.replace(HREF, (whole, _quote: string, href: string) => {
    const inscription = parseBtcfsUri(href.trim());
    if (!inscription) return whole;
    const at = picture.layers.findIndex(
      (l) => l.txid === inscription.txid && l.index === inscription.index
    );
    if (at < 0) throw new Error(`a layer ${href} is not among the picture's layers`);
    return whole.replace(href, dataUrl(files[at].mediaType, files[at].bytes));
  });
  return new Blob([svg], { type: 'image/svg+xml' });
}

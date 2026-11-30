'use client';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { cn } from '@/lib/utils';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { bitcoinTxHref, type BtcfsInscription } from '@/lib/btcfs';
import { INSCRIPTION_HOST, inscriptionTxUrl, Refused } from '@/lib/btcfs-inscription';
import {
  composePicture,
  layerKey,
  pictureAddress,
  pictureBudget,
  pictureLayers,
  pictureSrc,
  readLayers,
  REQUEST_LIMIT_MS,
  RequestTimeout,
  type ObjectPicture,
  type ReadFiles,
} from '@/lib/object-picture';
import { formatCount } from '@/lib/format-count';
import { inscriptionList } from '@/lib/dob-genes';
import { ExternalLink } from '@/components/ui/external-link';
import { NoBreak } from '@/components/ui/no-break';
import { ShortId } from '@/components/ui/short-id';
import { Facts, Separator, unitText } from '@/components/ui/units';
import { FRAME_STYLE } from '@/components/object/spore-preview';

/**
 * One inscription as the plate reads it: the txid at the row size (U-09), in words that break
 * between them, never inside one (B3 round 3); its two units hold, "Bitcoin tx" with its id and
 * "inscription i<n>". Linked to its Bitcoin transaction where the network has an explorer.
 */
export function InscriptionReading({
  inscription,
  network,
}: {
  inscription: BtcfsInscription;
  network: string;
}) {
  const href = bitcoinTxHref(inscription.txid, network);
  // a link's arrow is the last fact's, in its box: never a line of its own (lane C6's fix round)
  const label = (
    <Facts>
      <NoBreak>
        Bitcoin tx <ShortId value={inscription.txid} kind="hash" size="row" />
      </NoBreak>
      <Separator /> <NoBreak>inscription i{inscription.index}</NoBreak>
      {href && ' ↗'}
    </Facts>
  );
  return href ? (
    <a href={href} className="text-copper" target="_blank" rel="noopener noreferrer">
      {label}
    </a>
  ) : (
    <span className="text-copper">{label}</span>
  );
}

/** Where the picture is, said as the plate's first sentence ends. */
function whereWords(picture: ObjectPicture, network: string): ReactNode {
  switch (picture.kind) {
    case 'inscription':
      return (
        <>
          it is a Bitcoin inscription,{' '}
          <InscriptionReading inscription={picture.inscription} network={network} />
        </>
      );
    case 'layered':
      return (
        <>
          its decoder draws it from{' '}
          {picture.layers.length === 1
            ? 'a Bitcoin inscription'
            : unitText(formatCount(picture.layers.length, 'Bitcoin inscription'))}
          , {picture.layers.length === 1 ? '' : 'the first '}
          <InscriptionReading inscription={picture.layers[0]} network={network} />
        </>
      );
    case 'web':
      return (
        <>
          it is a file on a web server,{' '}
          <ExternalLink look="inline" href={picture.url} className="[overflow-wrap:anywhere]">
            {picture.url}
          </ExternalLink>
        </>
      );
    case 'elsewhere': {
      // a list of inscriptions names no one picture: how many, and that none is chosen
      const list = inscriptionList(picture.uri);
      if (list !== null)
        return (
          <>
            it points to {unitText(formatCount(list.length, 'Bitcoin inscription'))}, and none is
            named the picture
          </>
        );
      const scheme = picture.uri.match(/^([a-z][a-z0-9+.-]*):/i)?.[1].toLowerCase();
      const on =
        scheme === 'ipfs' || scheme === 'ipns'
          ? 'a file on IPFS'
          : scheme === 'ar'
            ? 'a file on Arweave'
            : 'a file outside CKB';
      return (
        <>
          it is {on}, <span className="[overflow-wrap:anywhere]">{picture.uri}</span>
        </>
      );
    }
  }
}

/** The host a click reads the picture from; null where this page names none. */
function hostOf(picture: ObjectPicture, network: string): string | null {
  if (picture.kind === 'web') return picture.host;
  if (picture.kind === 'elsewhere') return null;
  const first = picture.kind === 'inscription' ? picture.inscription : picture.layers[0];
  return inscriptionTxUrl(first.txid, network) === null ? null : INSCRIPTION_HOST;
}

type Load =
  | { state: 'idle' }
  | { state: 'loading'; read: number; total: number }
  | { state: 'loaded'; src: string }
  // `again`: whether another click can change it (READ-M3 M3-6 d)
  | { state: 'failed'; reason: string; again: boolean };

export interface OffChainPictureProps {
  picture: ObjectPicture;
  /** The object, for the image's name. */
  subject: string;
  /** What else the plate says of the picture (an m-NFT class's one file for every token). */
  note?: ReactNode;
}

/**
 * The plate of a picture that is not on CKB (polish 2026-11-26, finding 4.6, ruling 5, the owner's
 * words: "the page itself still fetches nothing off-chain; the reader clicks once, the image loads
 * in the page; the choice is not remembered").
 *
 * The plate says where the image is, at its left edge, in a caption that stays the same in every
 * state (a Bitcoin inscription and its transaction, a file on a named web server, IPFS); over it,
 * the picture's own square well, the size an on-chain picture is drawn at, holds the one control.
 * Nothing is fetched and no image element exists until the click. The click reads the picture
 * from the one host the caption names (an inscription: its Bitcoin transaction from mempool.space,
 * as that host sends it, which the page cannot check against Bitcoin; a web file: an `<img>` made
 * then, with no referrer) and draws it in the same well, so nothing on the page moves when the
 * host answers. From md up the well is its square in every state; on a phone it is its button
 * alone until the click, which gives it the square for the plate's life (reading, loaded, failed,
 * refused), the one change of its height and the reader's own (seventh round, READ-M6 M6-1). The
 * sentence under it that says what was asked of the host stands in one cell with every other the
 * plate can say, its box the tallest's, so the caption keeps its height too (eighth round, READ-M7
 * M7-2). A failed read says why, in the well, and offers the click
 * again. The state is this plate's own: no storage, no cookie, no shared cache; a page opened anew
 * starts unloaded. A picture at a place this page names no way to load from (IPFS, Arweave) is said
 * only: no control, and no empty well.
 */
/**
 * How long one request waits (fix round, READ-M M7; second fix round, READ-M2 M2-5: the limit is a
 * request's, not the click's): a read with no answer, or an image that never comes, fails then and
 * offers the click again, what was read kept. A click asks at most 16 requests (`PICTURE_LAYERS`), so
 * it ends within 16 × 20 s.
 */
const LIMIT_WORDS = `${REQUEST_LIMIT_MS / 1000} seconds`;

/**
 * The parts of an SVG drawn by a `<use>` of an address off CKB, which an SVG drawn as an image does
 * not draw (READ-M4 M4-5: established in Chrome): one sentence, on the plate and under a picture
 * drawn from CKB alike (fifth round, READ-M5 M5-5).
 */
export function UndrawnParts({ count, className }: { count: number; className?: string }) {
  return (
    <span className={className}>
      Its SVG has {unitText(formatCount(count, 'part'))} drawn by <code>&lt;use&gt;</code> from off
      CKB, which this page does not draw.
    </span>
  );
}

/**
 * What the plate says of an inscription's host, by what happened (fourth fix round, READ-M4 M4-3):
 * a click is named only where a control stands; after it, whether the host was asked and what it
 * sent was read and drawn.
 */
function inscriptionWords(host: string, load: Load, asked: boolean, read: boolean): string {
  if (load.state === 'idle') return `A click reads it from ${host}, as that host sends it`;
  if (load.state === 'loading') return `Reading it from ${host}, as that host sends it`;
  if (load.state === 'loaded' || read) return `Read from ${host}, as that host sent it`;
  if (load.again) return `A click reads it from ${host} again, as that host sends it`;
  return asked ? `Asked of ${host}, as that host sends it` : `This page did not ask ${host} for it`;
}

/** The same of a web file's host: asked on the click, or a click to come. */
function webWords(host: string, load: Load, asked: boolean): string {
  if (!asked)
    return `A click asks ${host} for it, with no referrer. Until then this page fetches nothing from it, and it keeps nothing.`;
  if (load.state === 'failed')
    return `Asked of ${host}, with no referrer; ${load.again ? 'a click asks again. ' : ''}This page keeps nothing.`;
  return `Asked of ${host} on the click, with no referrer; this page keeps nothing.`;
}

/**
 * Every sentence the plate's state can say of its host, in the order of a plate's life, by the two
 * functions above (lane M, eighth round, READ-M7 M7-2): they stand in one cell, the current one
 * seen, so the sentence's box is as tall as its tallest state and nothing under the plate moves
 * when the host answers.
 */
function hostSentences(picture: ObjectPicture, host: string): string[] {
  const idle: Load = { state: 'idle' };
  const loading: Load = { state: 'loading', read: 0, total: 1 };
  const loaded: Load = { state: 'loaded', src: '' };
  const again: Load = { state: 'failed', reason: '', again: true };
  const refused: Load = { state: 'failed', reason: '', again: false };
  // a web file's failure always offers the click again (`failed`'s default)
  if (picture.kind === 'web')
    return [
      webWords(host, idle, false),
      webWords(host, loading, true),
      webWords(host, again, true),
    ];
  const tail = `: ${inscriptionTail(picture)}`;
  return [
    inscriptionWords(host, idle, false, false),
    inscriptionWords(host, loading, false, false),
    inscriptionWords(host, loaded, true, true),
    inscriptionWords(host, again, true, false),
    inscriptionWords(host, refused, true, false),
    inscriptionWords(host, refused, false, false),
  ].map((words) => words + tail);
}

/** What an inscription's sentence says after its host's words, the same in every state. */
function inscriptionTail(picture: ObjectPicture): string {
  return `CKB names the Bitcoin ${picture.kind === 'layered' && new Set(picture.layers.map((l) => l.txid)).size > 1 ? 'transactions' : 'transaction'}, and this page cannot check the picture against Bitcoin.`;
}

export function OffChainPicture(props: OffChainPictureProps) {
  // the plate's state is its picture's: another picture is another plate (READ-M M14: a loaded
  // image stood under a caption that named another)
  return <Plate key={pictureAddress(props.picture)} {...props} />;
}

function Plate({ picture, subject, note }: OffChainPictureProps) {
  const network = useActiveNetwork();
  const host = hostOf(picture, network);
  const [load, setLoad] = useState<Load>({ state: 'idle' });
  const reading = useRef<AbortController | null>(null);
  const made = useRef<string | null>(null);
  // what this plate has read, kept for its next click (READ-M2 M2-5), and what is left of its
  // bound, for its life (READ-M3 M3-6 a)
  const files = useRef<ReadFiles>(new Map());
  const budget = useRef(pictureBudget());
  // whether this plate has asked its host, and read and drawn what it sent: the caption's words
  // (fourth fix round, READ-M4 M4-3)
  const asked = useRef(false);
  const read = useRef(false);
  const limit = useRef<ReturnType<typeof setTimeout> | null>(null);
  const figure = useRef<HTMLElement | null>(null);
  // the picture takes the focus the button had once it is drawn (READ-M M13: the button went, and
  // the focus with it), only if the reader left it there: the button gone, the focus is on the body
  // (or nowhere); a control the reader went to meanwhile keeps it, and the page does not scroll to
  // the picture (second fix round, READ-M2 M2-3)
  // the same when a refusal takes the button for good (READ-M3 M3-6 d): the plate says why
  const settled = load.state === 'loaded' || (load.state === 'failed' && !load.again);
  useEffect(() => {
    if (!settled) return;
    const at = document.activeElement;
    if (at === null || at === document.body) figure.current?.focus({ preventScroll: true });
  }, [settled]);
  const stopLimit = () => {
    if (limit.current !== null) clearTimeout(limit.current);
    limit.current = null;
  };
  useEffect(
    () => () => {
      stopLimit();
      reading.current?.abort();
      if (made.current) URL.revokeObjectURL(made.current);
    },
    []
  );
  const failed = (reason: string, again = true) => {
    stopLimit();
    setLoad({ state: 'failed', reason, again });
  };
  const start = () => {
    if (picture.kind === 'elsewhere') return;
    stopLimit();
    // a web file is the <img> the loading state makes, given up at the time limit
    if (picture.kind === 'web') {
      asked.current = true;
      setLoad({ state: 'loading', read: 0, total: 1 });
      const from = picture.host;
      limit.current = setTimeout(
        () => failed(`no image came from ${from} within ${LIMIT_WORDS}`),
        REQUEST_LIMIT_MS
      );
      return;
    }
    // an inscription, or a picture's layers, read here: each transaction once, each request within
    // its own limit, what was read kept; the line counts the layers, the failure says what happened
    const layers = pictureLayers(picture);
    const total = layers.length;
    const readCount = () => layers.filter((l) => files.current.has(layerKey(l))).length;
    setLoad({ state: 'loading', read: readCount(), total });
    const controller = new AbortController();
    reading.current = controller;
    readLayers(
      picture,
      network,
      files.current,
      budget.current,
      controller.signal,
      (count) => {
        if (!controller.signal.aborted) setLoad({ state: 'loading', read: count, total });
      },
      () => {
        asked.current = true;
      }
    )
      // the address is made inside the chain, so a refusal there is the failure sentence (third
      // fix round, READ-M3 M3-1: thrown in the fulfilment handler, it reached no handler and left
      // the button loading for ever)
      .then(() => {
        // every layer read whole: what the host sent was read (the caption says so of any refusal
        // after this point: READ-M4 M4-3)
        read.current = true;
        return pictureSrc(composePicture(picture, files.current));
      })
      .then(
        ({ src, objectUrl }) => {
          if (controller.signal.aborted) {
            if (objectUrl) URL.revokeObjectURL(src);
            return;
          }
          // the object URL made before is revoked before it is replaced (READ-M M14)
          if (made.current) URL.revokeObjectURL(made.current);
          made.current = objectUrl ? src : null;
          setLoad({ state: 'loaded', src });
        },
        (error: unknown) => {
          if (controller.signal.aborted) return;
          const why =
            error instanceof RequestTimeout
              ? `${host} did not ${error.answered ? 'finish answering' : 'answer'} within ${LIMIT_WORDS}`
              : (error as Error).message;
          failed(
            total > 1 ? `${readCount()} of ${total} layers read; ${why}` : why,
            !(error instanceof Refused)
          );
        }
      );
  };
  const src =
    load.state === 'loaded'
      ? load.src
      : load.state === 'loading' && picture.kind === 'web'
        ? picture.url
        : null;
  // what the page knows of the bytes it draws: the host that sent them (READ-M M1)
  const drawn = host ?? '';
  // the reader has clicked: from then on, for the plate's life, the well has its picture's square
  // on a phone too, so its one change of height is the click's (seventh round, READ-M6 M6-1: it
  // stayed its button's 68 px while it read and grew to 300 px, or by a failure's lines, when the
  // host answered)
  const clicked = load.state !== 'idle';
  // what the plate says of its host now, among every sentence it can say (eighth round, READ-M7
  // M7-2): a state the list does not hold is a bug in the list, said at once
  const sentences = host === null ? [] : hostSentences(picture, host);
  const said =
    host === null
      ? null
      : picture.kind === 'web'
        ? webWords(host, load, asked.current)
        : `${inscriptionWords(host, load, asked.current, read.current)}: ${inscriptionTail(picture)}`;
  if (said !== null && !sentences.includes(said))
    throw new Error(`${subject}: the plate says "${said}", which its sentences do not hold`);
  return (
    <figure ref={figure} tabIndex={-1} data-off-chain-picture="" className="m-0 min-w-0 space-y-3">
      {/* the read announced, in a region there before it changes (READ-M M13) */}
      <span role="status" className="sr-only">
        {load.state === 'loading'
          ? `Loading the image from ${host}…${load.total > 1 ? ` ${load.read} of ${load.total} layers read` : ''}`
          : load.state === 'loaded'
            ? 'The image loaded.'
            : ''}
      </span>
      {host !== null && (
        <div
          data-picture-frame=""
          // a square from md up, beside the facts; on a phone its button alone before the click
          // (lane M, sixth round, closing C1: a 300 × 300 dark square stood before the facts) and
          // its square from the click on
          className={cn(
            'relative w-full max-w-[300px] overflow-hidden md:aspect-square',
            clicked && 'aspect-square'
          )}
          style={FRAME_STYLE}
        >
          {src !== null && (
            <img
              src={src}
              alt={`${subject}: its image, as ${drawn} sent it`}
              referrerPolicy="no-referrer"
              onLoad={() => {
                if (picture.kind !== 'web') return;
                stopLimit();
                setLoad({ state: 'loaded', src });
              }}
              onError={() => {
                // an object URL the browser could not draw is revoked at once (READ-M2 M2-9)
                if (made.current) URL.revokeObjectURL(made.current);
                made.current = null;
                // a file read and kept that this browser could not draw draws no better on
                // another click (READ-M3 M3-6 d); a web server may send an image next time
                if (picture.kind === 'web') failed(`no image came from ${picture.host}`);
                else failed('this browser could not draw the file', false);
              }}
              className={
                load.state === 'loaded'
                  ? 'block h-full w-full object-contain'
                  : 'invisible absolute h-full w-full object-contain'
              }
            />
          )}
          {load.state !== 'loaded' && (
            // in the square's foot from md up; on a phone at its head, the button where it was
            // tapped and a failure's words under it (eighth round, READ-M7 M7-3: at the foot, the
            // click sent the button 232 px down, under the fold when tapped low): the column
            // reversed and packed to its end, which reversed is the top; inside the square from the
            // click on, and before it on a phone the controls are the short well itself
            <div
              data-well-controls=""
              className={cn(
                'flex flex-col-reverse items-start justify-end gap-2 p-4 md:flex-col',
                clicked ? 'absolute inset-0' : 'md:absolute md:inset-0'
              )}
            >
              {load.state === 'failed' && (
                <p
                  role="alert"
                  className="text-text text-small max-w-measure [overflow-wrap:anywhere]"
                >
                  The image did not load: {load.reason}.
                </p>
              )}
              {/* one control through the read: disabled while it reads, saying so (READ-M M13:
                  it was swapped for a line, and the focus went with it); none after a refusal
                  another click cannot change (READ-M3 M3-6 d) */}
              {(load.state !== 'failed' || load.again) && (
                <button
                  type="button"
                  onClick={start}
                  disabled={load.state === 'loading'}
                  // at least its one line tall, growing with its label (ninth round, READ-M8
                  // M8-5: "Loading from mempool.space… 3 of 9" is two lines in the well, and an
                  // h-9 box held one); inside the well's square, which does not change
                  className="bg-jade text-base-bg text-body focus-visible:outline-jade inline-flex min-h-9 items-center px-4 py-1.5 text-left font-mono font-medium transition-opacity hover:opacity-90 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 disabled:cursor-wait disabled:opacity-60"
                >
                  {load.state === 'loading'
                    ? `Loading from ${host}…${load.total > 1 ? ` ${load.read} of ${load.total}` : ''}`
                    : 'Load the image'}
                </button>
              )}
            </div>
          )}
        </div>
      )}
      {/* the words at the plate's left edge (4.6: they were the page's only centred text); a
          sentence, the reading ink at 13 px; after a load, what was done, in the past (third fix
          round, the lead's item i: "A click reads it" stood under the drawn picture) */}
      <figcaption className="text-text text-small max-w-measure min-w-0 space-y-1">
        <span className="block">Its image is not on CKB: {whereWords(picture, network)}.</span>{' '}
        {note && (
          <>
            <span className="block">{note}</span>{' '}
          </>
        )}
        {picture.kind === 'layered' && picture.undrawnParts > 0 && (
          <>
            <UndrawnParts count={picture.undrawnParts} className="block" />{' '}
          </>
        )}
        {host !== null ? (
          // one cell, every sentence the plate's state can say, the current one seen and heard:
          // the box is its tallest state's at every width (eighth round, READ-M7 M7-2: at 412 the
          // loaded sentence was a line shorter, and the page under the plate moved at the host's
          // moment)
          <span data-state-sentence="" className="grid">
            {sentences.map((sentence) => (
              <span
                key={sentence}
                aria-hidden={sentence === said ? undefined : true}
                // a host is anyone's text and one word: the sentence breaks anywhere, as the
                // plate's other minted text does, or the cell grows as wide as the host (ninth
                // round, READ-M8 M8-3: 585 px in a 300 px caption)
                className={cn(
                  'col-start-1 row-start-1 [overflow-wrap:anywhere]',
                  sentence !== said && 'invisible'
                )}
              >
                {sentence}
              </span>
            ))}
          </span>
        ) : (
          <span className="block">
            {picture.kind === 'elsewhere'
              ? 'This page names no way to load it from there.'
              : 'The Bitcoin network of testnet inscriptions is not established, so it is not loaded here.'}
          </span>
        )}
      </figcaption>
    </figure>
  );
}

'use client';
import type { SporeDetail, SporeDobDecoded } from '@/lib/api';
import { SporePreview } from '@/components/object/spore-preview';
import { detectPreview } from '@/lib/preview-utils';
import { hexBytes } from '@/lib/hex-bytes';
import { omigaDobHref, parseBtcfsUri } from '@/lib/btcfs';
import { inscriptionList } from '@/lib/dob-genes';
import { objectPicture, onCkbAt } from '@/lib/object-picture';
import { useActiveNetwork } from '@/hooks/useActiveNetwork';
import { ClassMark } from '@/components/ui/class-mark';
import { formatCount } from '@/lib/format-count';
import { SectionDisclosure } from '@/components/ui/section-disclosure';
import { ExternalLink } from '@/components/ui/external-link';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';
import {
  InscriptionReading,
  OffChainPicture,
  UndrawnParts,
} from '@/components/asset/off-chain-picture';
export interface ObjectMediaProps {
  object: SporeDetail;
  contentHex: string | null;
  decoded?: SporeDobDecoded;
  /**
   * Whether the media column carries the object's link to Omiga's page for it (lane U follow-up).
   * Default true; false leaves it out.
   */
  omigaLink?: boolean;
}

/**
 * The testnet line under a reading with no explorer link (which Bitcoin network testnet DOB
 * inscriptions name is not established).
 */
const NO_EXPLORER = (
  <span className="text-text text-small max-w-measure block">
    The Bitcoin network of testnet inscriptions is not established, so no explorer link is given.
  </span>
);

/**
 * What a btcfs reference points at, read from its URI: the Bitcoin transaction and inscription,
 * linked to an explorer where the network has one, else said in words. A `;`-list of inscriptions
 * (one value, the inscriptions an object can point at) is read one inscription each, through the
 * one path that decides what such a list is (`inscriptionList`, which traitDisplay counts: B3
 * round 4); a URI that is neither, a list with an element that is not an inscription included, is
 * said to be no inscription reference (anyone can mint spore content).
 */
function BtcfsReading({ uri, network }: { uri: string; network: string }) {
  const single = parseBtcfsUri(uri);
  const inscriptions = single ? [single] : inscriptionList(uri);
  if (inscriptions === null)
    return <p className="text-text text-small">Not a recognisable btcfs inscription reference.</p>;
  const readings = inscriptions.map((inscription) => (
    <InscriptionReading
      key={`${inscription.txid}i${inscription.index}`}
      inscription={inscription}
      network={network}
    />
  ));
  const linked = network === 'mainnet';
  if (readings.length === 1)
    return linked ? (
      readings[0]
    ) : (
      <p className="max-w-measure space-y-1">
        {readings[0]}
        {NO_EXPLORER}
      </p>
    );
  const list = (
    <ul aria-label="Inscriptions" className="space-y-1">
      {readings.map((reading) => (
        <li key={reading.key}>{reading}</li>
      ))}
    </ul>
  );
  return linked ? (
    list
  ) : (
    <div className="space-y-1">
      {list}
      {NO_EXPLORER}
    </div>
  );
}

/**
 * The object's picture where the head shows it (OB-14). Where it is not on CKB, the plate that says
 * where it is and loads it on the reader's click (`OffChainPicture`; polish 2026-11-26, 4.6, ruling
 * 5); where it is on CKB, the picture itself (`detectPreview`); else a placeholder. Omiga's page
 * for the object is one quiet way onward under it (it was a filled "View image ↗" button, the way
 * to see a picture the page did not draw: the plate's click is that way now).
 */
export function ObjectMedia({ object, contentHex, decoded, omigaLink = true }: ObjectMediaProps) {
  const network = useActiveNetwork();
  const omiga = omigaDobHref(object.typeScriptHash, network);
  const profile = object.mediaProfile;
  const bytes =
    contentHex === null
      ? undefined
      : Uint8Array.from(hexBytes(contentHex, object.sporeId), (b) => parseInt(b, 16));
  // what the page draws from CKB comes first (fix round, READ-M M2): the cell's own image or SVG,
  // the decoder's stored image, its render; a picture a decoded DOB names off CKB decides before it
  const onCkb = detectPreview(object.contentType, bytes, decoded);
  const reading = objectPicture(decoded?.traits);
  // an IMAGE trait the page cannot read is said in the placeholder (READ-M3 M3-4)
  const unreadable = reading?.kind === 'unreadable' ? reading.why : null;
  // parts drawn by a <use> from off CKB, which the page does not draw: said under what it draws
  // from CKB (READ-M5 M5-5)
  const undrawnParts = reading?.kind === 'onCkb' ? reading.undrawnParts : 0;
  const picture = reading?.kind === 'unreadable' || reading?.kind === 'onCkb' ? null : reading;
  const ckbfs = onCkbAt(decoded?.traits);
  // the inscription the plate names is read there; every other Bitcoin reference is read in the
  // disclosure that follows the plate (PB-15)
  const named =
    picture?.kind === 'inscription'
      ? picture.inscription
      : picture?.kind === 'layered'
        ? picture.layers[0]
        : null;
  const namedHere = (uri: string) => {
    const one = parseBtcfsUri(uri);
    return !!named && !!one && one.txid === named.txid && one.index === named.index;
  };
  const preview = picture || unreadable !== null ? null : onCkb;
  return (
    <section aria-label="Object media" className="min-w-0 space-y-4">
      {/* F2 objects (OB-6): the composition badge and its sentence now open the page hero. */}
      {picture ? (
        <OffChainPicture picture={picture} subject={`Object ${object.sporeId}`} />
      ) : preview ? (
        <div className="mx-auto max-w-[360px] space-y-3">
          <SporePreview
            preview={preview}
            physicality={profile?.tier === 'pure_ckb' ? 'onchain' : 'default'}
          />
          {undrawnParts > 0 && (
            <UndrawnParts
              count={undrawnParts}
              className="text-text text-small max-w-measure block"
            />
          )}
        </div>
      ) : (
        // Nothing renders here: a square placeholder with the class mark holds the place of the
        // picture.
        <figure
          aria-label="No picture shown here"
          // a square from md up, beside the facts; on a phone as tall as its words (sixth round,
          // closing C1: a 300 px dark square stood before the facts)
          className="border-base-border m-0 flex flex-col items-center justify-center gap-4 border p-6 text-center md:aspect-square"
        >
          <ClassMark kind="objects" size={24} />
          <p className="text-text text-small max-w-measure [overflow-wrap:anywhere]">
            {unitText(
              profile?.tier === 'decode_pending'
                ? 'Decode pending · awaiting DOB execution.'
                : unreadable !== null
                  ? `This page cannot read the picture’s layers: ${unreadable}.`
                  : ckbfs !== null
                    ? // a picture on CKB at a ckbfs:// address, which this page does not draw: said where
                      // it is (second fix round, READ-M2 M2-10)
                      // what a trait names, said as named: the page has read no such cell (third
                      // fix round, READ-M3 M3-8 f)
                      `It names its image at ${ckbfs}, a file on CKB, which this page does not draw.`
                    : 'No renderable media available.'
            )}
          </p>
          {undrawnParts > 0 && (
            <UndrawnParts
              count={undrawnParts}
              className="text-text text-small max-w-measure block"
            />
          )}
        </figure>
      )}
      {omigaLink && omiga && (
        <p className="text-small max-w-measure">
          <ExternalLink look="onward" href={omiga}>
            Omiga’s page for it
          </ExternalLink>
        </p>
      )}
      {profile && (
        // the library's inner disclosure (lane cd-fixes-controls, the disclosure sweep); its
        // references keep the 12 px they took from the disclosure
        <SectionDisclosure
          form="inner"
          summary={
            <Facts>
              Media dependencies
              <Separator /> {unitNode(formatCount(profile.sources.length, 'source'))}
            </Facts>
          }
        >
          <div className="text-text text-small">
            <ul className="space-y-3">
              {profile.sources.map((s, i) => (
                <li key={`${s.uri}:${i}`}>
                  <span className="text-text-dim text-meta">
                    <Facts>
                      {s.scheme}
                      <Separator /> {s.sourceLocation}
                      <Separator /> {s.dependencyTier}
                    </Facts>
                  </span>
                  {/* only the raw URI breaks anywhere; the words around it break between them */}
                  <div className="break-all">{s.uri}</div>
                  {/* A Bitcoin reference the plate does not name is read here. */}
                  {s.scheme === 'btcfs' && !namedHere(s.uri) && (
                    <div className="mt-1">
                      <BtcfsReading uri={s.uri} network={network} />
                    </div>
                  )}
                </li>
              ))}
            </ul>
            {profile.issues.map((issue) => (
              <p key={issue} className="max-w-measure mt-2">
                {issue}
              </p>
            ))}
          </div>
        </SectionDisclosure>
      )}
    </section>
  );
}

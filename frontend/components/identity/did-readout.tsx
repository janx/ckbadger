import type { DidPdsDistribution, ItemProtocol } from '@/lib/api';
import { AppLink } from '@/components/ui/app-link';
import { PromptHeading } from '@/components/ui/prompt-heading';
import { readDidDocument } from '@/lib/did-document';
import { CLASS_COLORS } from '@/lib/design-tokens';
import { formatUtc8Date } from '@/lib/utils';
import { Utc8Date } from '@/components/ui/utc8-date';
import { Facts, Separator, unitNode, unitText } from '@/components/ui/units';

type DidProtocol = Extract<ItemProtocol, { kind: 'did_ckb' }>;

function Row({
  term,
  field,
  children,
}: {
  term: string;
  field: string;
  children: React.ReactNode;
}) {
  return (
    <div className="border-row-rule grid min-w-0 gap-1 border-t py-3 sm:grid-cols-[210px_minmax(0,1fr)] sm:gap-4">
      <dt className="text-text-dim">
        {term}
        <span className="text-text-dim text-meta block">{field}</span>
      </dt>
      <dd className="flex min-w-0 flex-col gap-1">{children}</dd>
    </div>
  );
}

/**
 * The DID document, read (ID-D2): its handle with what it was before, its personal data
 * server, its signing key — each named with the document field it comes from. The document as
 * stored (CBOR) and the API's format number stay in tier 2 (ID-D4).
 */
export function DidDocumentReadout({ protocol }: { protocol: DidProtocol }) {
  const versions = protocol.versions;
  const n = versions.length;
  if (!n) throw new Error(`${protocol.itemId}: did:ckb has no versions`);
  // R1 (lane J): a version whose document the API cannot read has no reading (null).
  const docs = versions.map((v) =>
    v.decoded.documentUnreadable === null ? readDidDocument(v.decoded.document) : null
  );
  const current = docs[n - 1];
  const last = versions[n - 1].decoded;
  if (current === null || last.documentUnreadable !== null)
    return (
      <section aria-label="DID document" className="min-w-0 space-y-3">
        <PromptHeading
          command="DID document"
          args={`version ${n} of ${n}`}
          note="read from the cell"
        />
        <p className="text-text max-w-measure [overflow-wrap:anywhere]">
          The document in its cell cannot be read: {last.documentUnreadable}. The cell’s bytes are
          in the raw evidence below.
        </p>
      </section>
    );
  // The handle's last change: walk back while earlier versions name the same handles. A version
  // whose document cannot be read ends the walk: whether it named them is unknown.
  const same = (a: string[], b: string[]) => a.join('\n') === b.join('\n');
  let handleFrom = n - 1;
  while (handleFrom > 0) {
    const before = docs[handleFrom - 1];
    if (before === null || !same(before.handles, current.handles)) break;
    handleFrom--;
  }
  const previous = handleFrom > 0 ? docs[handleFrom - 1] : undefined;
  const keyChanged = (name: string, key: string) => {
    let from = n - 1;
    while (from > 0) {
      const before = docs[from - 1];
      if (before === null || !before.signingKeys.some((k) => k.name === name && k.key === key))
        break;
      from--;
    }
    return from;
  };
  return (
    <section aria-label="DID document" className="min-w-0 space-y-3">
      <PromptHeading
        command="DID document"
        args={`version ${n} of ${n}`}
        note="read from the cell"
      />
      <dl className="border-row-rule flex flex-col border-b">
        <Row term="Handle" field="alsoKnownAs">
          {current.handles.length ? (
            current.handles.map((h) => (
              <span key={h} className="text-text-bright text-body [overflow-wrap:anywhere]">
                at://{h}
              </span>
            ))
          ) : (
            <span className="text-text">none</span>
          )}
          {previous !== undefined && (
            <span className="text-text text-small">
              was{' '}
              <span className="text-text">
                {previous === null
                  ? 'not readable'
                  : previous.handles.length
                    ? previous.handles.map((h) => `at://${h}`).join(', ')
                    : 'no handle'}
              </span>{' '}
              until <Utc8Date timestamp={versions[handleFrom].cell.timestamp} />
            </span>
          )}
        </Row>
        {current.services.map((s) => (
          <Row
            key={s.name}
            term={s.name === 'atproto_pds' ? 'Personal data server' : s.name}
            field={`services.${s.name}`}
          >
            <a
              href={s.endpoint}
              rel="noreferrer"
              className="text-text-bright text-body [overflow-wrap:anywhere] hover:underline"
            >
              {s.endpoint} ↗
            </a>
            <span className="text-text text-small">
              <Facts>
                {s.type}
                {s.type === 'AtprotoPersonalDataServer' && (
                  <>
                    <Separator /> where its posts and data are kept, off chain
                  </>
                )}
              </Facts>
            </span>
          </Row>
        ))}
        {current.signingKeys.map((k) => {
          const from = keyChanged(k.name, k.key);
          return (
            <Row
              key={k.name}
              term={k.name === 'atproto' ? 'Signing key' : `Signing key · ${k.name}`}
              field={`verificationMethods.${k.name}`}
            >
              <span className="text-text-bright [overflow-wrap:anywhere]">{k.key}</span>
              <span className="text-text text-small">
                {unitNode(
                  from === 0
                    ? 'unchanged since creation'
                    : `set ${formatUtc8Date(versions[from].cell.timestamp)}`
                )}
              </span>
            </Row>
          );
        })}
      </dl>
      {current.unreadable.length > 0 && (
        <p className="text-text text-small max-w-measure">
          Not read here: {current.unreadable.join(', ')} — the document as stored is in the raw
          evidence below.
        </p>
      )}
    </section>
  );
}

const RANK_OPACITY = [1, 0.55, 0.3];

/**
 * "Among did:ckb" (ID-D3): every live did:ckb by the personal data server its document names,
 * this identity's server marked. Counts are the API's, whole-scope and exact.
 */
export function AmongDidCkb({
  distribution,
  endpoints,
  collectionHref,
}: {
  distribution: DidPdsDistribution;
  /**
   * This identity's own PDS endpoints (the API's `pdsEndpoints`); null when its document cannot
   * be read (R1, lane J).
   */
  endpoints: readonly string[] | null;
  collectionHref: string;
}) {
  const total = distribution.totalLiveIdentities;
  const groups = [...distribution.groups].sort((a, b) => b.count - a.count);
  const segments = [
    ...groups.map((g, i) => ({
      key: g.endpoint,
      label: g.endpoint.replace(/^https?:\/\//, ''),
      count: g.count,
      color: CLASS_COLORS.identities,
      opacity: RANK_OPACITY[Math.min(i, RANK_OPACITY.length - 1)],
      mine: endpoints !== null && endpoints.includes(g.endpoint),
    })),
    ...(distribution.withoutPds > 0
      ? [
          {
            key: '(none)',
            label: 'none named',
            count: distribution.withoutPds,
            color: CLASS_COLORS.ckb,
            opacity: 1,
            mine: endpoints !== null && endpoints.length === 0,
          },
        ]
      : []),
    // R1 (lane J): documents that cannot be read name no server anyone can count.
    ...(distribution.unreadableDocuments > 0
      ? [
          {
            key: '(unreadable)',
            label: 'document not readable',
            count: distribution.unreadableDocuments,
            color: CLASS_COLORS.ckb,
            opacity: RANK_OPACITY[RANK_OPACITY.length - 1],
            mine: endpoints === null,
          },
        ]
      : []),
  ];
  const named = segments.reduce((s, g) => s + g.count, 0);
  return (
    <section aria-label="Among did:ckb" className="min-w-0 space-y-3">
      <PromptHeading
        command="Among did:ckb"
        // a link is never 12 px (BRIEF-roles-rest part B): 13 px in the note's 12 px, an item of
        // the heading's wrapping row; the way to them, the count the sentence's (lane H fix round)
        note={
          <AppLink look="onward" href={collectionHref} className="text-small">
            Open the collection
          </AppLink>
        }
      />
      {/* the live count once, in the sentence the closing "the servers add up to …" is read
          against (polish lane H, 2.3; fix round, READ-F F12) */}
      <p className="max-w-measure">
        {unitText(
          `The ${total.toLocaleString('en-US')} live did:ckb identities, by the personal data server their documents name:`
        )}
      </p>
      <div
        role="img"
        aria-label={`did:ckb identities by personal data server: ${segments.map((s) => `${s.label} ${s.count}`).join(', ')}`}
        className="flex h-2.5 w-full gap-0.5 overflow-hidden"
      >
        {segments.map((s) => (
          <span
            key={s.key}
            className="min-w-1"
            style={{ flex: `${s.count} 0 0`, backgroundColor: s.color, opacity: s.opacity }}
          />
        ))}
      </div>
      <ul className="text-small flex flex-wrap gap-x-6 gap-y-1">
        {segments.map((s) => (
          <li key={s.key} className="flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className="h-2 w-2"
              style={{ backgroundColor: s.color, opacity: s.opacity }}
            />
            <span className={s.mine ? 'text-text-bright' : 'text-text'}>{s.label}</span>
            <span className="text-text-dim tabular-nums">{s.count.toLocaleString('en-US')}</span>
            {s.mine && <span className="text-text-dim">· this one</span>}
          </li>
        ))}
      </ul>
      {named !== total && (
        <p className="text-text text-small max-w-measure">
          An identity can name more than one server, so the servers add up to{' '}
          {named.toLocaleString('en-US')}.
        </p>
      )}
    </section>
  );
}

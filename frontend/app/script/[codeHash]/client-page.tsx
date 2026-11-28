'use client';

import { useEffect } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useRouter, useSearchParams } from '@/src/navigation';
import { api, type ScriptLookupInfo } from '@/lib/api';
import { scriptLookupKey } from '@/lib/script-pair';
import ScriptDetailPage from '@/app/scripts/[name]/client-page';
import { NotFoundPage } from '@/components/not-found-page';
import Link from '@/components/ui/link';
import { ReadFailure } from '@/components/read-failure';
import { DetailLayout, DetailSection } from '@/components/ui/detail-layout';
import { HeadId } from '@/components/ui/head-id';
import { TitleId } from '@/components/ui/title-id';
import { CELL_GAP_PX, ListTable, type ListColumn } from '@/components/ui/list-table';
import { SlotRow } from '@/components/ui/slot-row';
import { Labelled } from '@/components/ui/phone-row';
import { getScriptDetailHref } from '@/lib/detail-routes';
import { titleHash } from '@/lib/use-document-title';
import { retryTransientOnly } from '@/lib/query-client';
import { useAnsweredOnce } from '@/hooks/useAnsweredOnce';
import { isAwaited } from '@/lib/query-state';
import type { FirstReads } from '@/lib/first-reads';
import { shortenHash } from '@/lib/shorten';
import { formatNumber } from '@/lib/utils';
import { WIDEST_ROW_COUNT } from '@/lib/list-bounds';
import { PHONE_PART_GAP_PX, columnPx, fontPx, phoneHead, textPx } from '@/lib/type-metrics';

const UNKNOWN_SCRIPT_NAME = 'unknown';
/** What `/script/` takes besides a script name, as the not-an-id page says it. */
const CODE_HASH_RULE = 'a code hash is 0x and 64 hex digits.';

function hasKnownScriptName(name: string | null | undefined): boolean {
  return Boolean(name && name.trim() && name.trim().toLowerCase() !== UNKNOWN_SCRIPT_NAME);
}

function isHexScriptHash(value: string): boolean {
  return /^0x[0-9a-fA-F]{64}$/.test(value);
}

function normalizeScriptKind(value: string | null | undefined): 'lock' | 'type' | 'both' | null {
  if (value === 'lock' || value === 'type' || value === 'both') return value;
  if (value === 'lock+type') return 'both';
  return null;
}

/** The hash types a script can have on chain. */
const HASH_TYPES = ['type', 'data', 'data1', 'data2'] as const;

/**
 * The hash type asked, or null when none is: a script is its code hash and its hash type, and the
 * registry names the pair (lane rd/api-lock-names), so the page reads the pair asked and never
 * guesses one. Any other word is not a CKB hash type, and the page says so.
 */
function normalizeHashType(value: string | null | undefined): string | null {
  if (!value) return null;
  const normalized = value.trim().toLowerCase();
  if (!normalized) return null;
  if (!(HASH_TYPES as readonly string[]).includes(normalized))
    throw new Error(`/script: hash type ${JSON.stringify(value)} is not a CKB hash type`);
  return normalized;
}

/** The key of one pair's lookup, the reference page's read of the pair it is asked for. */
const pairLookupKey = (codeHash: string, hashType: string | null) =>
  ['script-lookup-detail', codeHash, hashType] as const;

/** The pairs on a code hash, every hash type asked at once: the page lists those that exist. */
function codeHashPairsQuery(codeHash: string) {
  return {
    queryKey: ['script-code-hash-pairs', codeHash] as const,
    queryFn: async (): Promise<ScriptLookupInfo[]> => {
      const result = await api.lookupScripts(
        HASH_TYPES.map((hashType) => ({ codeHash, hashType }))
      );
      return HASH_TYPES.map((hashType) => result[scriptLookupKey(codeHash, hashType)]).filter(
        (entry): entry is ScriptLookupInfo => entry !== undefined
      );
    },
    staleTime: Infinity,
    // a real failure is said at once; only the API's transient states are waited through
    retry: retryTransientOnly,
  };
}

/**
 * The read a code hash's first draw waits for (lane A3: warmed by its route before the navigation
 * commits), where the page is the code hash's own: a code hash asked alone, with no hash type.
 * A pair asked (`?hashType=`) is the reference page's, which resolves its pair first.
 */
export const firstReads: FirstReads = async ({ codeHash: raw }, { ask }, search) => {
  if (!raw) return;
  const id = decodeURIComponent(raw).trim();
  if (!isHexScriptHash(id) || search.get('hashType')) return;
  await ask(codeHashPairsQuery(`0x${id.slice(2).toLowerCase()}`));
};

/** A pair's name as a row writes it: the registry's, or "Unlabeled" (the scripts list's word). */
const pairName = (pair: ScriptLookupInfo) =>
  hasKnownScriptName(pair.name) ? pair.name.trim() : 'Unlabeled';

/**
 * The scripts' columns, each budgeted from what it holds (readability F3-e): the name at the body
 * step, 20 characters at its least, the flexible column; the hash type, as wide as "data2" or its
 * head; the live cells, as wide as the widest count a row writes or its head, the last column.
 */
function pairColumns(codeHash: string): ListColumn<ScriptLookupInfo>[] {
  return [
    {
      key: 'script',
      label: 'Script',
      minWidth: columnPx(textPx(20, fontPx('body')) + CELL_GAP_PX),
      width: 'auto',
      render: (pair) => <PairLink codeHash={codeHash} pair={pair} />,
    },
    {
      key: 'hashType',
      label: 'Hash type',
      minWidth: columnPx(
        Math.max(
          textPx('Hash type'.length, fontPx('meta')),
          textPx('data2'.length, fontPx('small'))
        ) + CELL_GAP_PX
      ),
      render: (pair) => <span>{pair.hashType}</span>,
    },
    {
      key: 'live',
      label: 'Live cells',
      minWidth: columnPx(
        Math.max(
          textPx('Live cells'.length, fontPx('meta')),
          textPx(WIDEST_ROW_COUNT.length, fontPx('small'))
        )
      ),
      numeric: true,
      render: (pair) => <span>{formatNumber(pair.liveCellsCount)}</span>,
    },
  ];
}

/**
 * Line 1 of a script on a phone: a name of 16 characters at the key's 14 px (134.4), the 12 px
 * between the parts and its live cells at their widest, "99,999,999" at the key's step (140) and
 * " live" at 13 px (39): 325.4 of a 360 px phone's 328 px line. A longer name drops the count under
 * it, whole and right-aligned (PhoneRow's rule).
 */
const PAIR_PHONE_HEAD_PX = phoneHead(
  'code hash scripts',
  textPx(16, fontPx('body')) +
    PHONE_PART_GAP_PX +
    textPx(WIDEST_ROW_COUNT.length, fontPx('body')) +
    textPx(' live'.length, fontPx('small'))
);

/** A pair's name, the link to its page (which goes on to its family's where it has one). */
function PairLink({ codeHash, pair }: { codeHash: string; pair: ScriptLookupInfo }) {
  return (
    <Link look="key" href={getScriptDetailHref({ codeHash, hashType: pair.hashType })}>
      {pairName(pair)}
    </Link>
  );
}

/**
 * A code hash alone names no script (polish lane O, 4.8: the page read as a failed load, a
 * body-size hash for a title, one sentence and four `by data` links, three with no name and no
 * count). The entity pages' head, as the script family page draws it: the breadcrumb, the h1 at the
 * entity size (the hash at the head size where its line holds it, TitleId) beside its kind word,
 * the full hash on its id line, the sentence of what a code hash is; then one row a script on it,
 * each a link to its own page: its name, its hash type, its live cells. A failed read says so
 * (`ReadFailure`). One script on the code hash (Nervos DAO's) is that script's page: the page goes
 * there and draws no head of its own on the way, so the h1 a reader sees is the script's alone.
 */
function CodeHashPairs({
  codeHash,
  pairs,
  error,
}: {
  codeHash: string;
  pairs: ScriptLookupInfo[] | undefined;
  error: Error | null;
}) {
  const router = useRouter();
  const queryClient = useQueryClient();
  const one = pairs?.length === 1 ? pairs[0] : null;
  useEffect(() => {
    if (!one) return;
    // the pair's page reads this very pair under its own key: it is handed the answer this page
    // holds, so it arrives once (READ-O O4: it asked again and drew a skeleton meanwhile); it still
    // decides the family in its one place
    queryClient.setQueryData(pairLookupKey(codeHash, one.hashType), one);
    router.replace(getScriptDetailHref({ codeHash, hashType: one.hashType }));
  }, [one, codeHash, router, queryClient]);
  if (!error && (pairs === undefined || one))
    return (
      <div className="min-h-screen">
        <main className="container mx-auto py-8">
          <p role="status" className="text-text text-body max-w-measure">
            {one ? 'Resolving script page…' : 'Reading the scripts on this code hash…'}
          </p>
        </main>
      </div>
    );
  return (
    <div className="min-h-screen">
      <main className="container mx-auto py-8">
        {/* the script pages' breadcrumb (lane D1): its link inline in the reading ink */}
        <nav aria-label="Breadcrumb" className="text-small mb-2">
          <Link href="/scripts" look="inline">
            Scripts
          </Link>
        </nav>
        <DetailLayout
          title={<TitleId form={(size) => shortenHash(codeHash, size)} />}
          documentTitle={[titleHash(codeHash), 'code hash']}
          // the kind word beside the name, as a script family's "lock script" stands beside its
          status={
            <span data-role="kind" className="text-text-dim text-body">
              code hash
            </span>
          }
          identity={<HeadId value={codeHash} kind="hash" copy="copy code hash" />}
          lede="A code hash alone names no script: a script is its code hash and its hash type."
        >
          <DetailSection title="Scripts on it">
            {error ? (
              <ReadFailure what="code hash's scripts" error={error} />
            ) : (
              <ListTable
                label="Scripts on this code hash"
                // a list of a few rows and three columns, its rules ending with its data on the
                // measure's width (lane K's rule), not across the page
                className="max-w-measure"
                columns={pairColumns(codeHash)}
                rows={pairs!}
                rowKey={(pair) => pair.hashType}
                empty="No script on this code hash is indexed."
                density="row"
                rowClassName={() => 'text-text'}
                mobileRow={(pair) => (
                  <SlotRow
                    testId="code-hash-script-row-mobile"
                    head={PAIR_PHONE_HEAD_PX}
                    name={<PairLink codeHash={codeHash} pair={pair} />}
                    figure={
                      <Labelled label="live" after>
                        {formatNumber(pair.liveCellsCount)}
                      </Labelled>
                    }
                    facts={[{ key: 'hashType', start: <>by {pair.hashType}</> }]}
                  />
                )}
              />
            )}
          </DetailSection>
        </DetailLayout>
      </main>
    </div>
  );
}

export interface ScriptByCodeHashPageProps {
  codeHash: string;
}

export default function ScriptByCodeHashPage({
  codeHash: routeCodeHash,
}: ScriptByCodeHashPageProps) {
  const router = useRouter();
  const searchParams = useSearchParams();
  const rawIdentifier = decodeURIComponent(routeCodeHash);
  const scriptIdentifier = rawIdentifier.trim();
  const isCodeHashIdentifier = isHexScriptHash(scriptIdentifier);
  // `/script/<name>` is an alias of the named page; `0x…` that is not 32 bytes is neither a code
  // hash nor a name.
  const isMalformedCodeHash = !isCodeHashIdentifier && /^0x/i.test(scriptIdentifier);
  const normalizedCodeHash = isCodeHashIdentifier
    ? `0x${scriptIdentifier.slice(2).toLowerCase()}`
    : scriptIdentifier;
  const initialHashType = normalizeHashType(searchParams.get('hashType'));
  const initialKind = normalizeScriptKind(searchParams.get('kind'));

  useEffect(() => {
    if (!scriptIdentifier || isCodeHashIdentifier || isMalformedCodeHash) {
      return;
    }

    router.replace(`/scripts/${encodeURIComponent(scriptIdentifier)}`);
  }, [isCodeHashIdentifier, isMalformedCodeHash, router, scriptIdentifier]);

  // The pair asked: the reference page's own read of it (its key and its shape, one fetch).
  const { data: knownScript } = useQuery({
    queryKey: pairLookupKey(normalizedCodeHash, initialHashType),
    queryFn: async () => {
      const pair = { codeHash: normalizedCodeHash, hashType: initialHashType! };
      const result = await api.lookupScripts([pair]);
      return result[scriptLookupKey(pair.codeHash, pair.hashType)] ?? null;
    },
    enabled: isCodeHashIdentifier && initialHashType !== null,
    staleTime: Infinity,
  });
  // With no hash type asked, every pair on the code hash: the page lists the ones that exist and
  // guesses none; it draws once that read has answered (lane A3, the route warms it)
  const pairsRead = useQuery({
    ...codeHashPairsQuery(normalizedCodeHash),
    enabled: isCodeHashIdentifier && initialHashType === null,
  });
  const pairsAnswered = useAnsweredOnce(isAwaited(pairsRead));
  // The family page the pair has: decided by ONE fact the lookup states, the family it names
  // (resolved or not: a retired Type ID the registry declares, a generic reference whose live code
  // is one family's). A pseudo deployment is named and has no family page; it, and an unnamed
  // pair, draw the reference page (registry 14, fix round P1).
  const family = knownScript?.familyId && hasKnownScriptName(knownScript.name) ? knownScript : null;

  useEffect(() => {
    if (!isCodeHashIdentifier || !family) {
      return;
    }

    const targetName = family.name.trim();
    const query = new URLSearchParams();
    query.set('ref', normalizedCodeHash);
    if (initialHashType) query.set('hashType', initialHashType);
    const redirectKind = initialKind ?? normalizeScriptKind(family.scriptKind);
    if (redirectKind) query.set('kind', redirectKind);
    const suffix = query.toString();

    router.replace(`/scripts/${encodeURIComponent(targetName)}${suffix ? `?${suffix}` : ''}`);
  }, [initialHashType, initialKind, isCodeHashIdentifier, family, normalizedCodeHash, router]);

  if (isMalformedCodeHash) {
    return <NotFoundPage notAnId={{ kind: 'script', reason: CODE_HASH_RULE }} />;
  }

  if (isCodeHashIdentifier && !initialHashType) {
    return (
      <CodeHashPairs
        codeHash={normalizedCodeHash}
        pairs={pairsAnswered ? pairsRead.data : undefined}
        error={pairsAnswered ? pairsRead.error : null}
      />
    );
  }

  // the placeholder only while the redirect to the family page is pending
  if (!isCodeHashIdentifier || family) {
    return (
      <div className="min-h-screen">
        <main className="container mx-auto py-8">
          <div className="text-text text-body">Resolving script page…</div>
        </main>
      </div>
    );
  }

  return <ScriptDetailPage codeHash={normalizedCodeHash} />;
}
